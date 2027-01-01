// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Navigation, mutation and filesystem operations of the explorer view.

use super::*;

impl ExplorerView {
    /// Enables Git status decorations for local roots.
    pub fn with_git(mut self, git: Arc<dyn GitService>) -> Self {
        self.git = Some(git);
        self
    }

    pub fn new(
        theme: Entity<ThemeStore>,
        host: ExplorerHost,
        tokio: TokioHandle,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&theme, |_, _, cx| cx.notify()).detach();
        // Auto-reveal follows the host's active editor. The
        // composition root re-notifies this view when that changes, since the
        // view does not observe the workspace entity directly.

        let drain = cx.spawn(async move |view, cx| loop {
            cx.background_executor().timer(DRAIN_INTERVAL).await;
            if view
                .update(cx, |this, cx| this.drain_watch_events(cx))
                .is_err()
            {
                break;
            }
        });

        let this = Self {
            theme,
            host,
            tokio,
            git: None,
            model: TreeModel {
                show_hidden: Self::settings(cx).show_hidden_by_default(),
                ..TreeModel::default()
            },
            selection: Vec::new(),
            clipboard: None,
            drop_target: None,
            edit_buffer: String::new(),
            edit_field: None,
            search_open: false,
            search_field: None,
            context_menu: None,
            overflow_menu: None,
            measured_width: None,
            confirm_delete: PresenceSlot::new(),
            pending_delete: None,
            focus: cx.focus_handle(),
            scroll: UniformListScrollHandle::new(),
            active_file: None,
            notification_destinations: HashMap::new(),
            pending_reveal: None,
            git_status: HashMap::new(),
            diagnostics: HashMap::new(),
            search_hits: Vec::new(),
            search_gen: 0,
            search_walking: false,
            dirty: Arc::new(Mutex::new(HashSet::new())),
            watched: HashSet::new(),
            debouncer: None,
            _drain: drain,
        };
        let center = notification_center(cx);
        cx.subscribe(&center, |this, _, event: &NotificationActionEvent, cx| {
            if event.action_id == OPEN_DESTINATION_ACTION {
                if let Some(path) = this
                    .notification_destinations
                    .remove(&event.notification_id)
                {
                    this.load_dir(path, true, cx);
                    cx.emit(ExplorerEvent::OpenDestination);
                }
            }
        })
        .detach();
        this
    }

    /// Point the Explorer at the active working directory and retain the host
    /// identity when that path belongs to an SSH session. No-op if neither
    /// root nor remote session changed.
    pub fn set_root(&mut self, target: Option<ExplorerRootTarget>, cx: &mut Context<Self>) {
        let root = target.as_ref().map(|target| PathBuf::from(&target.path));
        let remote = target.and_then(|target| target.remote);
        let remote_changed = self.model.remote_target != remote;
        self.model.remote_target = remote;
        let root_changed = self.model.set_root(root);
        if !root_changed {
            if !remote_changed {
                return;
            }
            // Path string unchanged but local/remote flipped underneath it —
            // force the same reset `set_root` does on an actual path change.
            self.model.generation += 1;
            self.model.nodes.clear();
            self.model.expanded.clear();
            self.model.pending_create = None;
            self.model.edit_mode = EditMode::None;
        }
        if let Some(reply) = self.pending_delete.take() {
            reply.send(Decision::Cancelled);
        }
        self.selection.clear();
        self.clipboard = None;
        self.drop_target = None;
        self.context_menu = None;
        self.overflow_menu = None;
        self.confirm_delete = PresenceSlot::new();
        self.edit_buffer.clear();
        self.edit_field = None;
        self.git_status.clear();
        self.search_hits.clear();
        if let Some(root) = self.model.root.clone() {
            self.load_dir(root, false, cx);
        }
        self.sync_watchers();
        self.poll_git(cx);
        self.reveal_active_file(cx);
        cx.notify();
    }

    /// Resolved Explorer settings, falling back to the shipped defaults when
    /// the settings store isn't up yet (headless tests).
    pub(super) fn settings(cx: &App) -> ExplorerSettings {
        ExplorerSettings::try_get(cx)
            .cloned()
            .unwrap_or_else(|| ExplorerSettings::from_settings(&Default::default()))
    }

    /// The host's active editor changed — re-evaluate auto-reveal. Called by
    /// the composition root, which observes the workspace on this view's behalf.
    pub fn notify_active_file_changed(&mut self, cx: &mut Context<Self>) {
        self.reveal_active_file(cx);
    }

    /// When auto-reveal is on, expand the active file's ancestor
    /// directories, mark it, and queue a scroll. No-op when the setting is
    /// off or the file is not under the current root.
    pub(super) fn reveal_active_file(&mut self, cx: &mut Context<Self>) {
        if !Self::settings(cx).auto_reveal_active_file() {
            if self.active_file.take().is_some() {
                cx.notify();
            }
            return;
        }
        let Some(root) = self.model.root.clone() else {
            return;
        };
        let path = self.host.active_file_path(cx).map(PathBuf::from);
        let Some(path) = path.filter(|p| p.starts_with(&root)) else {
            if self.active_file.take().is_some() {
                cx.notify();
            }
            return;
        };
        if self.active_file.as_deref() == Some(path.as_path()) {
            return;
        }
        // Expand + lazily load every ancestor directory between root and file.
        if let Ok(rel) = path.strip_prefix(&root) {
            let mut cur = root.clone();
            for comp in rel.components() {
                let next = cur.join(comp.as_os_str());
                if next != path {
                    self.model.expanded.insert(next.clone());
                    self.load_dir(next.clone(), false, cx);
                }
                cur = next;
            }
        }
        self.active_file = Some(path.clone());
        self.pending_reveal = Some(path);
        cx.notify();
    }

    pub(super) fn dispatch_command(
        &self,
        id: CommandId,
        mut args: serde_json::Value,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self.model.root.as_ref() else {
            return;
        };
        let Some(object) = args.as_object_mut() else {
            return;
        };
        object.insert(
            "root".to_string(),
            serde_json::Value::String(root.to_string_lossy().into_owned()),
        );
        if let Some(remote) = &self.model.remote_target {
            object.insert(
                "host".to_string(),
                serde_json::Value::String(remote.host_id.clone()),
            );
        }
        labonair_commands::dispatch_user(cx, id, args);
    }

    pub(super) fn dispatch_delete(&self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.dispatch_command(
            command_provider::DELETE,
            serde_json::json!({"paths": paths_argument(paths)}),
            cx,
        );
    }

    /// Refresh Git status decorations for a local root off the GPUI thread. Remote roots degrade
    /// gracefully — no decorations, same row geometry.
    pub(super) fn poll_git(&mut self, cx: &mut Context<Self>) {
        if !Self::settings(cx).git_decorations() || self.is_remote() {
            self.git_status.clear();
            return;
        }
        let Some(root) = self.model.root.clone() else {
            return;
        };
        if !root.is_absolute() {
            return;
        }
        let Some(git) = self.git.clone() else {
            return;
        };
        let request = self.tokio.spawn(async move {
            let path = root.to_string_lossy().into_owned();
            let repo = git.repo_root(path.clone(), None).await.ok()?;
            let status = git.status(path, None).await.ok()?;
            // Git resolves symlinks in the top level it reports.
            let real = tokio::fs::canonicalize(&root).await.ok()?;
            let prefix = real.strip_prefix(repo.trim_end()).ok()?.to_path_buf();
            Some((root, prefix, status))
        });
        cx.spawn(async move |view, cx| {
            let result = request.await.ok().flatten();
            let _ = view.update(cx, |this, cx| {
                let map = match result {
                    Some((root, prefix, status)) if this.model.root.as_ref() == Some(&root) => {
                        decorations(&status, &prefix, &root)
                    }
                    Some(_) => return,
                    None => HashMap::new(),
                };
                if map != this.git_status {
                    this.git_status = map;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Kick off a bounded, off-thread FS walk for the current
    /// query so search reaches directories lazy loading never opened.
    pub(super) fn spawn_search_walk(&mut self, cx: &mut Context<Self>) {
        let query = self.search_query(cx);
        self.search_gen += 1;
        let gen = self.search_gen;
        if query.is_empty() {
            self.search_hits.clear();
            self.search_walking = false;
            cx.notify();
            return;
        }
        if self.is_remote() {
            return;
        }
        let Some(root) = self.model.root.clone() else {
            return;
        };
        if !root.is_absolute() {
            return;
        }
        let show_hidden = self.model.show_hidden;
        self.search_walking = true;
        cx.notify();
        cx.spawn(async move |view, cx| {
            let hits = cx
                .background_executor()
                .spawn(async move {
                    bounded_fs_search(
                        &root,
                        &query,
                        show_hidden,
                        SEARCH_MAX_DEPTH,
                        SEARCH_MAX_VISITS,
                    )
                })
                .await;
            let _ = view.update(cx, |this, cx| {
                if this.search_gen != gen {
                    return;
                }
                this.search_hits = hits;
                this.search_walking = false;
                cx.notify();
            });
        })
        .detach();
    }

    /// Whether the current root lives on a remote host rather than the local
    /// disk. Gates local-only Git decorations, project-wide search, paste and
    /// drag/drop so a remote path can't be mistaken for a local one.
    pub(super) fn is_remote(&self) -> bool {
        self.model.remote_target.is_some()
    }

    /// Whether "Open in Terminal" lands in a terminal that already exists
    /// (remote root with a connected SSH terminal of its host) rather than
    /// opening a new one.
    pub(super) fn reveals_existing_terminal(&self, cx: &App) -> bool {
        self.model
            .remote_target
            .as_ref()
            .is_some_and(|target| self.host.has_remote_terminal(&target.host_id, cx))
    }

    pub(super) fn remote_session_id(&self) -> Option<String> {
        self.model
            .remote_target
            .as_ref()
            .map(|target| target.session_id.clone())
    }

    /// Rows are draggable and folders accept drops only for local roots: remote roots have no
    /// move or copy-in operation.
    pub(super) fn moves_files(&self) -> bool {
        !self.is_remote()
    }

    pub(super) fn notify_file_operation_success(
        &mut self,
        title: &'static str,
        summary: String,
        destination: PathBuf,
        cx: &mut Context<Self>,
    ) {
        let center = notification_center(cx);
        let id = center.update(cx, |center, cx| {
            center.push(
                Notification::success(title, summary)
                    .source("explorer")
                    .action(OPEN_DESTINATION_ACTION, "Open destination")
                    .toast_for(Duration::from_secs(8)),
                cx,
            )
        });
        let retained_ids: HashSet<_> = center
            .read(cx)
            .snapshots()
            .into_iter()
            .map(|notification| notification.id)
            .collect();
        self.notification_destinations
            .retain(|notification_id, _| retained_ids.contains(notification_id));
        if let Some(id) = id {
            self.notification_destinations.insert(id, destination);
        }
    }

    /// Announce a remote Explorer job. Hidden for the first 300ms so quick
    /// listings never flash the statusbar.
    pub(super) fn begin_activity(
        message: String,
        cx: &mut Context<Self>,
    ) -> Option<(Entity<ActivityCenter>, u64)> {
        let center = try_activity_center(cx)?;
        let draft = ActivityDraft::new(ActivityKind::FileJob, "explorer", message)
            .show_after(Duration::from_millis(300));
        let id = center.update(cx, |center, cx| center.begin(draft, cx));
        Some((center, id))
    }

    pub(super) fn end_activity(
        activity: Option<(Entity<ActivityCenter>, u64)>,
        cx: &mut gpui::AsyncApp,
    ) {
        if let Some((center, id)) = activity {
            center.update(cx, |center, cx| center.finish(id, cx)).ok();
        }
    }

    pub(super) fn load_dir(&mut self, path: PathBuf, force: bool, cx: &mut Context<Self>) {
        if !force && !self.model.needs_load(&path) {
            return;
        }
        // A refresh of an already-loaded directory (fs-watch churn, manual
        // "Refresh") keeps showing its current entries until the re-fetch
        // lands instead of flashing a `Row::Loading` placeholder over the
        // whole subtree — that collapse/repopulate was the Explorer flicker.
        let already_loaded = matches!(self.model.nodes.get(&path), Some(NodeState::Loaded { .. }));
        if !already_loaded {
            self.model.mark_loading(path.clone());
            cx.notify();
        }

        let gen = self.model.generation();
        let show_hidden = self.model.show_hidden;
        let path_str = path.to_string_lossy().to_string();

        if let Some(ssh_id) = self.remote_session_id() {
            let remote = self.host.remote_service();
            let label = path.file_name().map_or_else(
                || path_str.clone(),
                |name| name.to_string_lossy().to_string(),
            );
            let activity = Self::begin_activity(format!("Loading {label}\u{2026}"), cx);
            let jh = self
                .tokio
                .spawn(async move { remote.read_dir(ssh_id, path_str).await });
            cx.spawn(async move |view, cx| {
                let result = jh.await.unwrap_or_else(|e| Err(e.to_string()));
                Self::end_activity(activity, cx);
                let _ = view.update(cx, |this, cx| {
                    if this.model.generation() != gen {
                        return;
                    }
                    let new_state = match result {
                        Ok(list) => {
                            let mut entries: Vec<Entry> = list
                                .into_iter()
                                .filter(|e| show_hidden || !e.name.starts_with('.'))
                                .map(|e| Entry {
                                    name: e.name,
                                    is_dir: e.is_dir,
                                    is_ignored: false,
                                })
                                .collect();
                            entries.sort_by(|a, b| {
                                b.is_dir
                                    .cmp(&a.is_dir)
                                    .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                            });
                            NodeState::Loaded {
                                entries,
                                has_more: false,
                            }
                        }
                        Err(message) => {
                            let path_label = path.display().to_string();
                            notification_center(cx).update(cx, |center, cx| {
                                center.push(
                                    Notification::problem(
                                        &crate::problems::FOLDER_LOAD_FAILED,
                                        "Could not read the remote directory.",
                                    )
                                    .source("explorer")
                                    .details(message.clone())
                                    .dedupe_key(format!("explorer:load:{path_label}")),
                                    cx,
                                );
                            });
                            NodeState::Error
                        }
                    };
                    // Skip the write + notify entirely when a background
                    // refresh came back identical to what's already shown.
                    if this.model.nodes.get(&path) != Some(&new_state) {
                        this.model.set_node(path.clone(), new_state);
                        cx.notify();
                    }
                });
            })
            .detach();
            return;
        }

        cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { tree::read_dir_page(&path_str, 0, PAGE_LIMIT, show_hidden) })
                .await;
            let _ = view.update(cx, |this, cx| {
                if this.model.generation() != gen {
                    return;
                }
                let new_state = match result {
                    Ok(page) => {
                        let entries = page
                            .entries
                            .into_iter()
                            .map(|e| Entry {
                                name: e.name,
                                is_dir: matches!(e.kind, tree::EntryKind::Dir),
                                is_ignored: e.is_ignored,
                            })
                            .collect();
                        NodeState::Loaded {
                            entries,
                            has_more: page.has_more,
                        }
                    }
                    Err(message) => {
                        let path_label = path.display().to_string();
                        notification_center(cx).update(cx, |center, cx| {
                            center.push(
                                Notification::problem(
                                    &crate::problems::FOLDER_LOAD_FAILED,
                                    "Could not read the directory.",
                                )
                                .source("explorer")
                                .details(message.clone())
                                .dedupe_key(format!("explorer:load:{path_label}")),
                                cx,
                            );
                        });
                        NodeState::Error
                    }
                };
                // Skip the write + notify entirely when a background refresh
                // (fs-watch debounce, manual Refresh) came back identical to
                // what's already on screen — this is what stops the sidebar
                // from flashing empty/"Loading" on every no-op checkup.
                if this.model.nodes.get(&path) != Some(&new_state) {
                    this.model.set_node(path.clone(), new_state);
                    this.sync_watchers();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn toggle_expanded(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.model.toggle_expanded(path.clone()) {
            self.load_dir(path, false, cx);
        }
        cx.notify();
    }

    pub(super) fn toggle_show_hidden(&mut self, cx: &mut Context<Self>) {
        for path in self.model.toggle_show_hidden() {
            self.load_dir(path, true, cx);
        }
        cx.notify();
    }

    pub(super) fn toggle_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_open = !self.search_open;
        if self.search_open {
            let field = self.search_field.get_or_insert_with(|| {
                let field =
                    cx.new(|cx| InputState::new(window, cx).placeholder("Search files\u{2026}"));
                cx.subscribe(&field, |this, _, ev: &InputEvent, cx| {
                    if matches!(ev, InputEvent::Change) {
                        this.spawn_search_walk(cx);
                        cx.notify();
                    }
                })
                .detach();
                field
            });
            field.update(cx, |state, cx| state.focus(window, cx));
        } else {
            // Closing search drops the transient overlay + its extra hits.
            self.search_hits.clear();
            self.search_walking = false;
        }
        cx.notify();
    }

    pub(super) fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(field) = &self.search_field {
            field.update(cx, |state, cx| state.set_value("", window, cx));
        }
        self.search_hits.clear();
        self.search_walking = false;
        cx.notify();
    }

    pub(super) fn select(&mut self, path: PathBuf, additive: bool, cx: &mut Context<Self>) {
        if additive {
            if let Some(i) = self.selection.iter().position(|p| p == &path) {
                self.selection.remove(i);
            } else {
                self.selection.push(path);
            }
        } else {
            self.selection.clear();
            self.selection.push(path);
        }
        cx.notify();
    }

    pub(super) fn is_selected(&self, path: &Path) -> bool {
        self.selection.iter().any(|p| p == path)
    }

    /// Paths a drag/copy/cut acts on: the whole selection when `path` is part
    /// of it, otherwise just `path`.
    pub(super) fn action_paths(&self, path: &Path) -> Vec<PathBuf> {
        if self.is_selected(path) && self.selection.len() > 1 {
            self.selection.clone()
        } else {
            vec![path.to_path_buf()]
        }
    }

    pub(super) fn clip_set(&mut self, op: ClipOp, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.context_menu = None;
        if paths.is_empty() {
            return;
        }
        self.clipboard = Some(Clipboard { op, paths });
        cx.notify();
    }

    pub(super) fn clip_clear(&mut self, cx: &mut Context<Self>) {
        self.clipboard = None;
        cx.notify();
    }

    /// Drop of a dragged row (or rows) onto a directory — move.
    pub(super) fn drop_move(
        &mut self,
        srcs: Vec<PathBuf>,
        dest_dir: PathBuf,
        cx: &mut Context<Self>,
    ) {
        self.drop_target = None;
        let srcs: Vec<PathBuf> = srcs
            .into_iter()
            .filter(|s| can_drop_into(s, &dest_dir))
            .collect();
        if srcs.is_empty() {
            return;
        }
        let mut reload: Vec<PathBuf> = vec![dest_dir.clone()];
        let mut paths = Vec::new();
        for s in &srcs {
            if let Some(parent) = s.parent() {
                reload.push(parent.to_path_buf());
            }
            self.model.expanded.remove(s);
            paths.push(s.to_string_lossy().to_string());
        }
        self.selection.clear();
        let count = paths.len();
        let action_destination = dest_dir.clone();
        let dir_s = dest_dir.to_string_lossy().to_string();
        cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    for p in &paths {
                        mutate::move_into_sync(p, &dir_s)?;
                    }
                    Ok::<(), String>(())
                })
                .await;
            let _ = view.update(cx, |this, cx| match result {
                Ok(()) => {
                    for d in reload {
                        this.load_dir(d, true, cx);
                    }
                    this.notify_file_operation_success(
                        "Files moved",
                        format!("{count} item{} moved.", if count == 1 { "" } else { "s" }),
                        action_destination,
                        cx,
                    );
                }
                Err(message) => {
                    notification_center(cx).update(cx, |c, cx| {
                        c.push(
                            Notification::problem(&crate::problems::MOVE_FAILED, message)
                                .source("explorer")
                                .toast_for(Duration::from_secs(8)),
                            cx,
                        );
                    });
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// External OS file drop into the tree — copy into the target directory.
    pub(super) fn drop_external(
        &mut self,
        srcs: Vec<PathBuf>,
        dest_dir: PathBuf,
        cx: &mut Context<Self>,
    ) {
        self.drop_target = None;
        if srcs.is_empty() {
            return;
        }
        let paths: Vec<String> = srcs
            .iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect();
        let dir_s = dest_dir.to_string_lossy().to_string();
        cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { mutate::copy_into_sync(&paths, &dir_s).map(|v| v.len()) })
                .await;
            let _ = view.update(cx, |this, cx| match result {
                Ok(n) => {
                    let action_destination = dest_dir.clone();
                    this.load_dir(dest_dir, true, cx);
                    this.notify_file_operation_success(
                        "Files copied",
                        format!("{n} item{} copied.", if n == 1 { "" } else { "s" }),
                        action_destination,
                        cx,
                    );
                }
                Err(message) => {
                    notification_center(cx).update(cx, |c, cx| {
                        c.push(
                            Notification::problem(&crate::problems::COPY_FAILED, message)
                                .source("explorer")
                                .toast_for(Duration::from_secs(8)),
                            cx,
                        );
                    });
                }
            });
        })
        .detach();
        cx.notify();
    }

    // --- inline create / rename ---

    /// Spins up the real [`InputState`] for the inline row, seeds it with
    /// `initial`, focuses it and wires Enter → commit.
    pub(super) fn open_edit_field(
        &mut self,
        initial: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let initial = initial.to_string();
        let field = cx.new(|cx| InputState::new(window, cx).default_value(initial));
        let view = cx.entity();
        window
            .subscribe(&field, cx, move |_, ev: &InputEvent, window, cx| match ev {
                InputEvent::PressEnter { .. } => view.update(cx, |this, cx| {
                    this.commit_edit(cx);
                    window.focus(&this.focus);
                }),
                InputEvent::Blur => view.update(cx, |this, cx| this.on_edit_blur(cx)),
                _ => {}
            })
            .detach();
        field.update(cx, |state, cx| state.focus(window, cx));
        self.edit_field = Some(field);
    }

    pub(super) fn on_edit_blur(&mut self, cx: &mut Context<Self>) {
        self.commit_edit(cx);
    }

    pub(super) fn begin_create(
        &mut self,
        parent: PathBuf,
        is_dir: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = None;
        self.model.expanded.insert(parent.clone());
        self.load_dir(parent.clone(), false, cx);
        self.model.pending_create = Some(PendingCreate { parent, is_dir });
        self.model.edit_mode = EditMode::Create;
        self.edit_buffer.clear();
        self.open_edit_field("", window, cx);
        cx.notify();
    }

    pub(super) fn begin_rename(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = None;
        self.edit_buffer = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        self.model.edit_mode = EditMode::Rename(path);
        self.model.pending_create = None;
        let seed = self.edit_buffer.clone();
        self.open_edit_field(&seed, window, cx);
        cx.notify();
    }

    pub(super) fn cancel_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.model.edit_mode = EditMode::None;
        self.model.pending_create = None;
        self.edit_buffer.clear();
        self.edit_field = None;
        window.focus(&self.focus);
        cx.notify();
    }

    pub(super) fn commit_edit(&mut self, cx: &mut Context<Self>) {
        if let Some(field) = &self.edit_field {
            self.edit_buffer = field.read(cx).value().to_string();
        }
        let name = self.edit_buffer.trim().to_string();
        let edit_mode = std::mem::replace(&mut self.model.edit_mode, EditMode::None);
        let pending_create = self.model.pending_create.take();
        self.edit_buffer.clear();
        self.edit_field = None;

        match edit_mode {
            EditMode::None => {}
            EditMode::Create => {
                if !name.is_empty() {
                    if let Some(pending) = pending_create {
                        let id = if pending.is_dir {
                            command_provider::NEW_FOLDER
                        } else {
                            command_provider::NEW_FILE
                        };
                        self.dispatch_command(
                            id,
                            serde_json::json!({"dir": path_argument(&pending.parent), "name": name}),
                            cx,
                        );
                    }
                }
            }
            EditMode::Rename(from) => {
                if !name.is_empty()
                    && Some(name.as_str()) != from.file_name().and_then(|n| n.to_str())
                {
                    self.dispatch_command(
                        command_provider::RENAME,
                        serde_json::json!({"path": path_argument(&from), "name": name}),
                        cx,
                    );
                }
            }
        }
        cx.notify();
    }

    pub(super) fn request_delete(
        &mut self,
        paths: Vec<PathBuf>,
        reply: labonair_commands::DecisionSender,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = None;
        if let Some(pending) = self.pending_delete.take() {
            pending.send(Decision::Cancelled);
        }
        self.pending_delete = Some(reply);
        self.confirm_delete.open(paths);
        cx.notify();
    }

    /// Dismiss the delete confirmation with an exit fade (idempotent).
    pub(super) fn close_delete_confirm(&mut self, cx: &mut Context<Self>) {
        let motion = Palette::from_theme(self.theme.read(cx)).motion;
        self.confirm_delete.close(&motion);
        if let Some(reply) = self.pending_delete.take() {
            reply.send(Decision::Cancelled);
        }
        cx.notify();
    }

    pub(super) fn confirm_delete_now(&mut self, cx: &mut Context<Self>) {
        let Some(_) = self
            .confirm_delete
            .mounted()
            .filter(|(_, closing)| !closing)
        else {
            return;
        };
        let motion = Palette::from_theme(self.theme.read(cx)).motion;
        self.confirm_delete.close(&motion);
        if let Some(reply) = self.pending_delete.take() {
            reply.send(Decision::Confirmed);
        }
        cx.notify();
    }

    // --- context-menu actions ---

    /// The current local root directory, if any.
    pub fn root(&self) -> Option<PathBuf> {
        self.model.root.clone()
    }

    pub(super) fn sync_watchers(&mut self) {
        let target: HashSet<PathBuf> = self
            .model
            .watch_targets()
            .into_iter()
            .filter(|p| p.is_dir())
            .collect();

        if target == self.watched {
            return;
        }

        if self.debouncer.is_none() {
            let dirty = self.dirty.clone();
            match new_debouncer(
                WATCH_DEBOUNCE,
                move |res: notify_debouncer_mini::DebounceEventResult| {
                    if let Ok(events) = res {
                        let mut set = dirty
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        for ev in events {
                            if let Some(parent) = ev.path.parent() {
                                set.insert(parent.to_path_buf());
                            }
                        }
                    }
                },
            ) {
                Ok(d) => self.debouncer = Some(d),
                Err(err) => {
                    tracing::warn!(%err, "explorer: failed to create fs watcher");
                    return;
                }
            }
        }

        let Some(debouncer) = self.debouncer.as_mut() else {
            return;
        };
        for path in target.difference(&self.watched) {
            let _ = debouncer.watcher().watch(path, RecursiveMode::NonRecursive);
        }
        for path in self.watched.difference(&target) {
            let _ = debouncer.watcher().unwatch(path);
        }
        self.watched = target;
    }

    pub(super) fn drain_watch_events(&mut self, cx: &mut Context<Self>) {
        let dirs: Vec<PathBuf> = {
            let mut set = self
                .dirty
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if set.is_empty() {
                return;
            }
            set.drain().collect()
        };
        let mut changed = false;
        for dir in dirs {
            if self.model.nodes.contains_key(&dir) {
                self.load_dir(dir, true, cx);
                changed = true;
            }
        }
        // A filesystem change under the root may also change Git status.
        if changed {
            self.poll_git(cx);
        }
    }
}
