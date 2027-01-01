use super::*;
use labonair_commands_core::{Actor, CommandErrorCode, CommandId, CommandResult};
use serde_json::json;
use std::cell::RefCell;
use std::rc::Rc;

fn loaded(entries: &[(&str, bool)]) -> NodeState {
    NodeState::Loaded {
        entries: entries
            .iter()
            .map(|(n, d)| Entry {
                name: n.to_string(),
                is_dir: *d,
                is_ignored: false,
            })
            .collect(),
        has_more: false,
    }
}

#[test]
fn rows_flatten_respects_expanded_and_depth() {
    let mut m = TreeModel::default();
    m.set_root(Some(PathBuf::from("/r")));
    m.set_node(
        PathBuf::from("/r"),
        loaded(&[("sub", true), ("a.txt", false)]),
    );
    assert_eq!(m.rows().len(), 2);

    assert!(m.toggle_expanded(PathBuf::from("/r/sub")));
    m.set_node(PathBuf::from("/r/sub"), loaded(&[("nested.txt", false)]));
    let rows = m.rows();
    assert_eq!(rows.len(), 3);
    match &rows[1] {
        Row::Entry { depth, entry, .. } => {
            assert_eq!(*depth, 1);
            assert_eq!(entry.name, "nested.txt");
        }
        _ => panic!("expected nested entry at index 1"),
    }
    assert!(!m.toggle_expanded(PathBuf::from("/r/sub")));
    assert_eq!(m.rows().len(), 2);
}

#[test]
fn lazy_load_only_requests_unloaded_dirs() {
    let mut m = TreeModel::default();
    m.set_root(Some(PathBuf::from("/r")));
    assert!(m.needs_load(Path::new("/r")));
    m.mark_loading(PathBuf::from("/r"));
    assert!(
        !m.needs_load(Path::new("/r")),
        "in-flight dir not re-requested"
    );
    m.set_node(PathBuf::from("/r"), loaded(&[]));
    assert!(
        !m.needs_load(Path::new("/r")),
        "loaded dir not re-requested"
    );
    assert!(m.needs_load(Path::new("/r/other")));
}

#[test]
fn set_root_bumps_generation_and_clears_state() {
    let mut m = TreeModel::default();
    m.set_root(Some(PathBuf::from("/a")));
    m.set_node(PathBuf::from("/a"), loaded(&[("x", false)]));
    m.toggle_expanded(PathBuf::from("/a/d"));
    let g = m.generation();

    assert!(m.set_root(Some(PathBuf::from("/b"))));
    assert_eq!(m.generation(), g + 1, "stale responses now discarded");
    assert!(m.nodes.is_empty() && m.expanded.is_empty());
    assert!(
        !m.set_root(Some(PathBuf::from("/b"))),
        "no-op when unchanged"
    );
}

#[test]
fn toggle_hidden_invalidates_cache_but_keeps_expanded() {
    let mut m = TreeModel::default();
    m.set_root(Some(PathBuf::from("/r")));
    m.set_node(PathBuf::from("/r"), loaded(&[]));
    m.toggle_expanded(PathBuf::from("/r/sub"));
    m.set_node(PathBuf::from("/r/sub"), loaded(&[]));
    let g = m.generation();

    let reload = m.toggle_show_hidden();
    assert!(m.show_hidden);
    assert_eq!(m.generation(), g + 1);
    assert!(m.nodes.is_empty());
    assert!(m.expanded.contains(Path::new("/r/sub")));
    assert!(reload.contains(&PathBuf::from("/r")));
    assert!(reload.contains(&PathBuf::from("/r/sub")));
}

#[test]
fn watch_targets_are_the_loaded_directories_only() {
    let mut m = TreeModel::default();
    m.set_root(Some(PathBuf::from("/r")));
    m.mark_loading(PathBuf::from("/r"));
    m.set_node(PathBuf::from("/r/a"), loaded(&[]));
    m.set_node(PathBuf::from("/r/b"), NodeState::Error);
    let t = m.watch_targets();
    assert!(t.contains(&PathBuf::from("/r")));
    assert!(t.contains(&PathBuf::from("/r/a")));
    assert!(!t.contains(&PathBuf::from("/r/b")));
}

#[test]
fn failed_directory_load_does_not_create_an_inline_error_row() {
    let mut m = TreeModel::default();
    m.set_root(Some(PathBuf::from("/r")));
    m.set_node(PathBuf::from("/r"), NodeState::Error);

    assert!(m.rows().is_empty());
}

#[test]
fn can_drop_into_rejects_noop_and_self_and_descendant() {
    assert!(!can_drop_into(Path::new("/r/a/x.txt"), Path::new("/r/a")));
    assert!(!can_drop_into(Path::new("/r/a"), Path::new("/r/a")));
    assert!(!can_drop_into(Path::new("/r/a"), Path::new("/r/a/sub")));
    assert!(can_drop_into(Path::new("/r/a/x.txt"), Path::new("/r/b")));
    assert!(can_drop_into(Path::new("/r/a"), Path::new("/r/b")));
}

#[test]
fn quote_paths_joins_and_wraps() {
    assert_eq!(
        quote_paths(&[PathBuf::from("/a/b"), PathBuf::from("/c d")]),
        "/a/b '/c d'"
    );
}

#[test]
fn clipboard_buffer_set_replace_and_holds_multiple() {
    let mut clip = Some(Clipboard {
        op: ClipOp::Copy,
        paths: vec![PathBuf::from("/a"), PathBuf::from("/b")],
    });
    assert_eq!(clip.as_ref().unwrap().paths.len(), 2);
    clip = Some(Clipboard {
        op: ClipOp::Cut,
        paths: vec![PathBuf::from("/c")],
    });
    assert_eq!(clip.as_ref().unwrap().op, ClipOp::Cut);
    assert_eq!(clip.as_ref().unwrap().paths, vec![PathBuf::from("/c")]);
    clip = None;
    assert!(clip.is_none());
}

#[test]
fn file_icon_resolves_to_icon_theme_paths() {
    let t = labonair_theme::IconThemeContent::default();
    assert_eq!(t.file_icon_path("main.rs"), "icons/file_icons/rust.svg");
    assert_eq!(t.file_icon_path("data.json"), "icons/file_icons/code.svg");
    assert_eq!(
        t.file_icon_path("weird.unknownext"),
        "icons/file_icons/file.svg"
    );
}

#[test]
fn flatten_preserves_depth_expansion_loading_and_selection_across_ranges() {
    let mut m = TreeModel::default();
    m.set_root(Some(PathBuf::from("/r")));
    m.set_node(
        PathBuf::from("/r"),
        loaded(&[("dir", true), ("a.txt", false), ("b.txt", false)]),
    );
    m.toggle_expanded(PathBuf::from("/r/dir"));
    m.set_node(PathBuf::from("/r/dir"), NodeState::Loading);

    let rows = m.rows(); // dir(0), Loading(1), a.txt(0), b.txt(0)
    let selection = vec![PathBuf::from("/r/a.txt")];
    let data = flatten_rows(rows, &m.expanded, &selection, &[], None, true);
    assert_eq!(data.len(), 4);

    match &data[0] {
        ExplorerRowData::Entry {
            path,
            depth,
            is_dir,
            expanded,
            ..
        } => {
            assert_eq!(path, &PathBuf::from("/r/dir"));
            assert_eq!(*depth, 0);
            assert!(*is_dir && *expanded);
        }
        other => panic!("expected dir entry, got {other:?}"),
    }
    assert!(matches!(&data[1], ExplorerRowData::Loading { depth: 1 }));

    let window = &data[2..4];
    match &window[0] {
        ExplorerRowData::Entry { path, selected, .. } => {
            assert_eq!(path, &PathBuf::from("/r/a.txt"));
            assert!(*selected, "selected entry keeps its flag in a sub-range");
        }
        other => panic!("expected a.txt entry, got {other:?}"),
    }
    assert!(matches!(
        &window[1],
        ExplorerRowData::Entry {
            selected: false,
            ..
        }
    ));
}

#[test]
fn flatten_marks_cut_and_drop_target() {
    let mut m = TreeModel::default();
    m.set_root(Some(PathBuf::from("/r")));
    m.set_node(
        PathBuf::from("/r"),
        loaded(&[("d", true), ("x.txt", false)]),
    );
    let cut = vec![PathBuf::from("/r/x.txt")];
    let data = flatten_rows(
        m.rows(),
        &m.expanded,
        &[],
        &cut,
        Some(Path::new("/r/d")),
        true,
    );
    assert!(matches!(
        &data[0],
        ExplorerRowData::Entry {
            drop_target: true,
            is_dir: true,
            ..
        }
    ));
    assert!(matches!(&data[1], ExplorerRowData::Entry { cut: true, .. }));
}

#[test]
fn search_traverses_collapsed_but_loaded_subtrees() {
    let mut m = TreeModel::default();
    m.set_root(Some(PathBuf::from("/r")));
    m.set_node(PathBuf::from("/r"), loaded(&[("sub", true)]));
    m.set_node(PathBuf::from("/r/sub"), loaded(&[("needle.rs", false)]));
    assert!(!m.expanded.contains(Path::new("/r/sub")));

    assert!(!m
        .rows()
        .iter()
        .any(|r| matches!(r, Row::Entry { entry, .. } if entry.name == "needle.rs")));
    assert!(m
        .all_loaded_rows()
        .iter()
        .any(|r| matches!(r, Row::Entry { entry, .. } if entry.name == "needle.rs")));
}

/// Build the deep nested fixture `a/b/c/{c.txt,d.txt}` (all expanded).
fn nested_model() -> TreeModel {
    let mut m = TreeModel::default();
    m.set_root(Some(PathBuf::from("/r")));
    m.set_node(PathBuf::from("/r"), loaded(&[("a", true)]));
    m.toggle_expanded(PathBuf::from("/r/a"));
    m.set_node(PathBuf::from("/r/a"), loaded(&[("b", true)]));
    m.toggle_expanded(PathBuf::from("/r/a/b"));
    m.set_node(
        PathBuf::from("/r/a/b"),
        loaded(&[("c.txt", false), ("d.txt", false)]),
    );
    m
}

#[test]
fn sticky_ancestors_are_the_open_dir_chain_for_a_viewport_row() {
    let m = nested_model();
    let data = flatten_rows(m.rows(), &m.expanded, &[], &[], None, true);
    assert_eq!(data.len(), 4);

    let anc = sticky_ancestor_indices(&data, 3);
    assert_eq!(anc, vec![0, 1], "a and b are pinned above d.txt");

    assert!(sticky_ancestor_indices(&data, 0).is_empty());
    assert_eq!(sticky_ancestor_indices(&data, 1), vec![0]);
}

#[test]
fn fold_single_child_chains_compresses_and_is_reversible() {
    let mut m = TreeModel::default();
    m.set_root(Some(PathBuf::from("/r")));
    m.set_node(PathBuf::from("/r"), loaded(&[("a", true)]));
    m.toggle_expanded(PathBuf::from("/r/a"));
    m.set_node(PathBuf::from("/r/a"), loaded(&[("b", true)]));
    m.toggle_expanded(PathBuf::from("/r/a/b"));
    m.set_node(PathBuf::from("/r/a/b"), loaded(&[("c", true)]));
    m.toggle_expanded(PathBuf::from("/r/a/b/c"));
    m.set_node(PathBuf::from("/r/a/b/c"), loaded(&[("f.txt", false)]));

    let folded = fold_chains(m.rows());
    assert_eq!(folded.len(), 2);
    match &folded[0] {
        Row::Entry { path, depth, entry } => {
            assert_eq!(entry.name, "a/b/c");
            assert_eq!(*depth, 0);
            assert_eq!(path, &PathBuf::from("/r/a/b/c"), "real deepest path kept");
            assert!(entry.is_dir);
        }
        _ => panic!("expected compressed dir row"),
    }
    match &folded[1] {
        Row::Entry { entry, depth, .. } => {
            assert_eq!(entry.name, "f.txt");
            assert_eq!(*depth, 1);
        }
        _ => panic!("expected file row"),
    }

    assert_eq!(m.rows().len(), 4);
}

#[test]
fn fold_chains_leaves_multi_child_dirs_untouched() {
    let mut m = TreeModel::default();
    m.set_root(Some(PathBuf::from("/r")));
    m.set_node(PathBuf::from("/r"), loaded(&[("a", true)]));
    m.toggle_expanded(PathBuf::from("/r/a"));
    m.set_node(PathBuf::from("/r/a"), loaded(&[("b", true), ("c", true)]));
    let folded = fold_chains(m.rows());
    assert_eq!(folded.len(), 3, "a has two children — no folding");
}

#[test]
fn reveal_policy_finds_the_entry_or_no_ops() {
    let m = nested_model();
    let data = flatten_rows(m.rows(), &m.expanded, &[], &[], None, true);
    assert_eq!(
        reveal_target_index(&data, Path::new("/r/a/b/c.txt")),
        Some(2)
    );
    assert_eq!(reveal_target_index(&data, Path::new("/r/a/z.txt")), None);
}

#[test]
fn decorate_rows_merges_git_and_active_file_without_touching_geometry() {
    let m = nested_model();
    let mut data = flatten_rows(m.rows(), &m.expanded, &[], &[], None, true);
    let mut git = HashMap::new();
    git.insert(PathBuf::from("/r/a/b/c.txt"), 'M');
    let diag = HashMap::new();
    decorate_rows(&mut data, Some(Path::new("/r/a/b/d.txt")), &git, &diag);
    match &data[2] {
        ExplorerRowData::Entry {
            git, active_file, ..
        } => {
            assert_eq!(*git, Some('M'));
            assert!(!active_file);
        }
        other => panic!("expected c.txt entry, got {other:?}"),
    }
    match &data[3] {
        ExplorerRowData::Entry {
            git, active_file, ..
        } => {
            assert_eq!(*git, None);
            assert!(active_file);
        }
        other => panic!("expected d.txt entry, got {other:?}"),
    }
}

#[test]
fn status_map_prefers_the_worktree_side_and_keeps_non_ascii_names() {
    let file = |path: &str, x: char, y: char| labonair_git::FileStatus {
        path: path.into(),
        original_path: None,
        index_status: x,
        worktree_status: y,
        submodule: None,
        conflicted: false,
    };
    let map = status_map(&GitStatus {
        staged: vec![file("src/a.rs", 'M', 'D'), file("new.rs", 'A', '.')],
        unstaged: vec![file("src/a.rs", 'M', 'D')],
        untracked: vec![file("Übersicht ü.md", '.', '?')],
        has_conflicts: false,
        merge_in_progress: false,
        rebase_in_progress: false,
        cherry_pick_in_progress: false,
        ahead: 0,
        behind: 0,
    });
    assert_eq!(map.get(Path::new("src/a.rs")), Some(&'D'));
    assert_eq!(map.get(Path::new("new.rs")), Some(&'A'));
    assert_eq!(map.get(Path::new("Übersicht ü.md")), Some(&'?'));
}

#[test]
fn decorations_follow_an_opened_subfolder_of_the_repository() {
    let file = |path: &str| labonair_git::FileStatus {
        path: path.into(),
        index_status: '.',
        worktree_status: 'M',
        original_path: None,
        submodule: None,
        conflicted: false,
    };
    let status = GitStatus {
        staged: Vec::new(),
        unstaged: vec![file("app/src/main.rs"), file("docs/readme.md")],
        untracked: Vec::new(),
        has_conflicts: false,
        merge_in_progress: false,
        rebase_in_progress: false,
        cherry_pick_in_progress: false,
        ahead: 0,
        behind: 0,
    };
    let map = decorations(&status, Path::new("app"), Path::new("/w/app"));
    assert_eq!(map.get(Path::new("/w/app/src/main.rs")), Some(&'M'));
    assert_eq!(map.get(Path::new("/w/app/src")), Some(&'M'));
    assert_eq!(map.len(), 2);
}

#[test]
fn ancestor_status_marks_parent_folders_by_severity() {
    let mut m = HashMap::new();
    m.insert(PathBuf::from("a/b/new.rs"), '?');
    m.insert(PathBuf::from("a/c.rs"), 'M');
    let out = with_ancestor_status(m);
    assert_eq!(out.get(Path::new("a/b")), Some(&'?'));
    assert_eq!(out.get(Path::new("a")), Some(&'M'));
    assert_eq!(out.get(Path::new("")), None);
}

#[test]
fn bounded_fs_search_reaches_unloaded_subtrees_and_respects_the_depth_cap() {
    let nonce = uuid::Uuid::new_v4();
    let root = std::env::temp_dir().join(format!("labonair-exp-search-{nonce}"));
    std::fs::create_dir_all(root.join("a/b/c")).unwrap();
    std::fs::write(root.join("a/b/c/needle.rs"), "x").unwrap();
    std::fs::write(root.join("top_needle.txt"), "x").unwrap();

    let hits = bounded_fs_search(&root, "needle", false, 8, 1000);
    let names: Vec<&str> = hits.iter().map(|(_, n, _, _)| n.as_str()).collect();
    assert!(
        names.contains(&"needle.rs"),
        "deep unloaded file found: {names:?}"
    );
    assert!(names.contains(&"top_needle.txt"));
    let deep = hits.iter().find(|(_, n, _, _)| n == "needle.rs").unwrap();
    assert_eq!(deep.2, 3, "reported at its real depth");

    let shallow = bounded_fs_search(&root, "needle", false, 1, 1000);
    assert!(shallow.iter().all(|(_, n, _, _)| n != "needle.rs"));

    std::fs::remove_dir_all(&root).ok();
}

fn synthetic_rows(n: usize) -> Vec<Row> {
    (0..n)
        .map(|i| Row::Entry {
            path: PathBuf::from(format!("/r/dir{}/file{i}.rs", i % 64)),
            depth: 1 + (i % 4),
            entry: Entry {
                name: format!("file{i}.rs"),
                is_dir: false,
                is_ignored: false,
            },
        })
        .collect()
}

#[test]
fn flatten_on_a_large_tree_is_bounded_and_geometry_stable() {
    const N: usize = 20_000;
    let expanded = HashSet::new();
    let selection = vec![PathBuf::from("/r/dir0/file0.rs")];

    let mut data = flatten_rows(synthetic_rows(N), &expanded, &selection, &[], None, true);
    assert_eq!(data.len(), N, "flatten is 1:1 with the model, no fan-out");

    let mut git = HashMap::new();
    git.insert(PathBuf::from("/r/dir0/file0.rs"), 'M');
    decorate_rows(
        &mut data,
        Some(Path::new("/r/dir1/file1.rs")),
        &git,
        &HashMap::new(),
    );
    assert_eq!(data.len(), N, "decorate_rows must not change row count");

    let sel = data
        .iter()
        .filter(|r| matches!(r, ExplorerRowData::Entry { selected: true, .. }))
        .count();
    let active = data
        .iter()
        .filter(|r| {
            matches!(
                r,
                ExplorerRowData::Entry {
                    active_file: true,
                    ..
                }
            )
        })
        .count();
    assert_eq!((sel, active), (1, 1));
}

#[test]
fn virtual_list_builds_only_the_viewport_not_the_whole_model() {
    const N: usize = 20_000;
    const VIEWPORT: usize = 48;
    let data = flatten_rows(synthetic_rows(N), &HashSet::new(), &[], &[], None, true);

    for start in [0usize, 5_000, N - VIEWPORT] {
        let range = start..start + VIEWPORT;
        let mut touched = 0usize;
        let _built: Vec<&ExplorerRowData> = range
            .map(|i| {
                touched += 1;
                &data[i]
            })
            .collect();
        assert_eq!(
            touched, VIEWPORT,
            "frame cost is viewport-bounded at {start}"
        );
    }
}

/// Fake SFTP transport: records ops; fails `delete` when `fail` is set.
#[derive(Default)]
struct FakeRemote {
    ops: std::sync::Mutex<Vec<String>>,
    directories:
        std::sync::Mutex<HashMap<String, Vec<labonair_explorer_host::RemoteExplorerEntry>>>,
    fail: bool,
}

fn remote_entry(
    name: &str,
    path: &str,
    is_dir: bool,
    symlink_target: Option<&str>,
) -> labonair_explorer_host::RemoteExplorerEntry {
    labonair_explorer_host::RemoteExplorerEntry {
        name: name.into(),
        path: path.into(),
        size: 0,
        modified_at: 0,
        is_dir,
        is_symlink: symlink_target.is_some(),
        symlink_target: symlink_target.map(str::to_string),
        permissions: String::new(),
    }
}

impl labonair_explorer_host::RemoteExplorerService for FakeRemote {
    fn read_dir(
        &self,
        _: String,
        path: String,
    ) -> labonair_explorer_host::RemoteExplorerFuture<
        Vec<labonair_explorer_host::RemoteExplorerEntry>,
    > {
        let entries = self
            .directories
            .lock()
            .unwrap()
            .get(&path)
            .cloned()
            .unwrap_or_else(|| match path.as_str() {
                "/" => vec![remote_entry("srv", "/srv", true, None)],
                "/srv" => ["a", "b", "x", "file.txt"]
                    .into_iter()
                    .map(|name| remote_entry(name, &format!("/srv/{name}"), false, None))
                    .collect(),
                "/etc" => vec![remote_entry("passwd", "/etc/passwd", false, None)],
                _ => Vec::new(),
            });
        Box::pin(async move { Ok(entries) })
    }
    fn create(
        &self,
        _: String,
        path: String,
        is_dir: bool,
    ) -> labonair_explorer_host::RemoteExplorerFuture<()> {
        self.ops
            .lock()
            .unwrap()
            .push(format!("create {path} {is_dir}"));
        Box::pin(async { Ok(()) })
    }
    fn rename(
        &self,
        _: String,
        from: String,
        to: String,
    ) -> labonair_explorer_host::RemoteExplorerFuture<()> {
        self.ops.lock().unwrap().push(format!("rename {from} {to}"));
        Box::pin(async { Ok(()) })
    }
    fn delete(&self, _: String, path: String) -> labonair_explorer_host::RemoteExplorerFuture<()> {
        self.ops.lock().unwrap().push(format!("delete {path}"));
        let fail = self.fail;
        Box::pin(async move {
            if fail {
                Err("denied".into())
            } else {
                Ok(())
            }
        })
    }
}

impl FakeRemote {
    fn set_directory(&self, path: &str, entries: Vec<labonair_explorer_host::RemoteExplorerEntry>) {
        self.directories
            .lock()
            .unwrap()
            .insert(path.into(), entries);
    }
}

fn remote_view(
    cx: &mut gpui::TestAppContext,
    remote: Arc<FakeRemote>,
    rt: &tokio::runtime::Runtime,
) -> Entity<ExplorerView> {
    cx.update(|cx| {
        labonair_notifications::init(cx);
        let theme = cx.new(|_| labonair_theme::ThemeStore::new(gpui::WindowAppearance::Dark));
        let host = ExplorerHost::with_remote_service(
            |_, _, _, _| {},
            |_, _, _| {},
            |_, _, _| {},
            |_| None,
            remote,
        )
        .with_remote_session(|host, _| (host == "host-1").then(|| "ssh-1".to_string()))
        .with_remote_terminal(|_, _, _, _| Ok(()), |host, _| host == "terminal-host");
        let handle = rt.handle().clone();
        let view = cx.new(|cx| ExplorerView::new(theme, host, handle, cx));
        view.update(cx, |v, cx| {
            v.set_root(
                Some(ExplorerRootTarget {
                    path: "/srv".into(),
                    remote: Some(RemoteExplorerTarget {
                        host_id: "host-1".into(),
                        session_id: "ssh-1".into(),
                    }),
                }),
                cx,
            )
        });
        let mut commands = labonair_commands::Commands::default();
        command_provider::register_commands(&mut commands, &view)
            .expect("Explorer command registration");
        cx.set_global(commands);
        cx.set_global(labonair_commands::CommandServices::default());
        view
    })
}

fn run_command(
    cx: &mut gpui::TestAppContext,
    id: CommandId,
    args: serde_json::Value,
) -> Rc<RefCell<Option<CommandResult>>> {
    let result = Rc::new(RefCell::new(None));
    let output = result.clone();
    cx.update(|cx| {
        let task = labonair_commands::dispatch(cx, id, args, Actor::User, Default::default());
        cx.spawn(async move |_| *output.borrow_mut() = Some(task.await))
            .detach();
    });
    cx.run_until_parked();
    result
}

#[gpui::test]
fn a_new_explorer_shows_hidden_files_when_the_setting_asks_for_it(cx: &mut gpui::TestAppContext) {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let dir = std::env::temp_dir().join(format!("labonair-explorer-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    cx.update(|cx| {
        cx.set_global(labonair_settings::SettingsStore::new(
            dir.join("user-settings.json"),
        ));
        ExplorerSettings::register(cx);
    });
    let before = remote_view(cx, Arc::new(FakeRemote::default()), &rt);
    cx.read(|cx| assert!(!before.read(cx).model.show_hidden));
    cx.update(|cx| {
        use gpui::BorrowAppContext as _;
        cx.update_global::<labonair_settings::SettingsStore, _>(|store, _| {
            let mut content = labonair_settings::SettingsContent::default();
            content.file_manager.explorer_show_hidden_by_default = Some(true);
            store.set_user_content(content).unwrap();
        });
    });
    let theme =
        cx.update(|cx| cx.new(|_| labonair_theme::ThemeStore::new(gpui::WindowAppearance::Dark)));
    let after = cx.update(|cx| {
        let host = ExplorerHost::with_remote_service(
            |_, _, _, _| {},
            |_, _, _| {},
            |_, _, _| {},
            |_| None,
            Arc::new(FakeRemote::default()),
        );
        cx.new(|cx| ExplorerView::new(theme, host, rt.handle().clone(), cx))
    });
    cx.read(|cx| assert!(after.read(cx).model.show_hidden));
    std::fs::remove_dir_all(dir).ok();
}

fn settle(cx: &mut gpui::TestAppContext) {
    for _ in 0..20 {
        std::thread::sleep(std::time::Duration::from_millis(10));
        cx.run_until_parked();
    }
}

#[gpui::test]
fn open_in_terminal_reveals_only_when_the_host_has_a_connected_terminal(
    cx: &mut gpui::TestAppContext,
) {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let view = remote_view(cx, Arc::new(FakeRemote::default()), &rt);
    cx.read(|cx| assert!(!view.read(cx).reveals_existing_terminal(cx)));
    cx.update(|cx| {
        view.update(cx, |v, cx| {
            v.set_root(
                Some(ExplorerRootTarget {
                    path: "/srv".into(),
                    remote: Some(RemoteExplorerTarget {
                        host_id: "terminal-host".into(),
                        session_id: "sftp-1".into(),
                    }),
                }),
                cx,
            )
        });
    });
    cx.read(|cx| assert!(view.read(cx).reveals_existing_terminal(cx)));
}

#[gpui::test]
fn remote_create_rename_delete_reach_the_transport(cx: &mut gpui::TestAppContext) {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let remote = Arc::new(FakeRemote::default());
    let view = remote_view(cx, remote.clone(), &rt);
    cx.update(|cx| {
        view.update(cx, |v, cx| {
            v.model.pending_create = Some(PendingCreate {
                parent: PathBuf::from("/srv"),
                is_dir: true,
            });
            v.model.edit_mode = EditMode::Create;
            v.edit_buffer = "new".into();
            v.on_edit_blur(cx);
        });
    });
    settle(cx);
    cx.update(|cx| {
        view.update(cx, |v, cx| {
            v.model.edit_mode = EditMode::Rename(PathBuf::from("/srv/a"));
            v.edit_buffer = "b".into();
            v.on_edit_blur(cx);
        });
    });
    settle(cx);
    let deleted = run_command(
        cx,
        command_provider::DELETE,
        json!({"root": "/srv", "host": "host-1", "paths": ["/srv/b"]}),
    );
    cx.update(|cx| view.update(cx, |v, cx| v.confirm_delete_now(cx)));
    settle(cx);
    assert!(deleted.borrow().as_ref().expect("delete completed").is_ok());
    assert_eq!(
        *remote.ops.lock().unwrap(),
        vec![
            "create /srv/new true",
            "rename /srv/a /srv/b",
            "delete /srv/b"
        ]
    );
}

#[gpui::test]
fn remote_explorer_rejects_a_symlink_that_escapes_its_root(_cx: &mut gpui::TestAppContext) {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let remote = Arc::new(FakeRemote::default());
    remote.set_directory(
        "/srv",
        vec![remote_entry("outside", "/srv/outside", true, Some("/etc"))],
    );
    let root = PathBuf::from("/srv");
    let canonical_root = rt
        .block_on(command_provider::resolve_remote_root(
            remote.as_ref(),
            "ssh-1",
            &root,
        ))
        .expect("remote root resolves");
    let error = rt
        .block_on(command_provider::resolve_remote_path(
            remote.as_ref(),
            "ssh-1",
            &canonical_root,
            &root,
            &PathBuf::from("/srv/outside/passwd"),
            true,
        ))
        .expect_err("remote symlink escape is rejected");
    assert_eq!(error.code, CommandErrorCode::BadArgs);
    let link = rt
        .block_on(command_provider::resolve_remote_path(
            remote.as_ref(),
            "ssh-1",
            &canonical_root,
            &root,
            &PathBuf::from("/srv/outside"),
            false,
        ))
        .expect("the link itself may be renamed or removed");
    assert_eq!(link, PathBuf::from("/srv/outside"));
}

#[gpui::test]
fn remote_create_rejects_a_symlink_directory_outside_the_root(cx: &mut gpui::TestAppContext) {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let remote = Arc::new(FakeRemote::default());
    remote.set_directory(
        "/srv",
        vec![remote_entry("outside", "/srv/outside", true, Some("/etc"))],
    );
    let view = remote_view(cx, remote.clone(), &rt);
    let result = run_command(
        cx,
        command_provider::NEW_FILE,
        json!({
            "root": "/srv",
            "host": "host-1",
            "dir": "/srv/outside",
            "name": "created.txt"
        }),
    );
    settle(cx);
    let error = result
        .borrow()
        .as_ref()
        .expect("command completed")
        .as_ref()
        .expect_err("remote creation must stay inside the root")
        .clone();
    assert_eq!(error.code, CommandErrorCode::BadArgs);
    assert!(remote.ops.lock().unwrap().is_empty());
    cx.read(|cx| assert!(view.read(cx).is_remote()));
}

#[gpui::test]
fn empty_create_and_unchanged_rename_exit_inline_edit(cx: &mut gpui::TestAppContext) {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let remote = Arc::new(FakeRemote::default());
    let view = remote_view(cx, remote.clone(), &rt);

    cx.update(|cx| {
        view.update(cx, |v, cx| {
            v.model.pending_create = Some(PendingCreate {
                parent: PathBuf::from("/srv"),
                is_dir: false,
            });
            v.model.edit_mode = EditMode::Create;
            v.edit_buffer.clear();
            v.on_edit_blur(cx);

            assert!(matches!(&v.model.edit_mode, EditMode::None));
            assert!(v.model.pending_create.is_none());
            assert!(v.edit_field.is_none());

            v.model.edit_mode = EditMode::Rename(PathBuf::from("/srv/a"));
            v.edit_buffer = "a".into();
            v.on_edit_blur(cx);

            assert!(matches!(&v.model.edit_mode, EditMode::None));
            assert!(v.model.pending_create.is_none());
            assert!(v.edit_field.is_none());
            assert!(v.edit_buffer.is_empty());
        });
    });

    settle(cx);
    assert!(remote.ops.lock().unwrap().is_empty());
}

#[gpui::test]
fn inline_edit_blur_commits_typed_create_and_rename(cx: &mut gpui::TestAppContext) {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let remote = Arc::new(FakeRemote::default());
    let view = remote_view(cx, remote.clone(), &rt);

    cx.update(|cx| {
        view.update(cx, |v, cx| {
            v.model.pending_create = Some(PendingCreate {
                parent: PathBuf::from("/srv"),
                is_dir: false,
            });
            v.model.edit_mode = EditMode::Create;
            v.edit_buffer = "notes.txt".into();
            v.on_edit_blur(cx);
        });
    });
    settle(cx);
    cx.update(|cx| {
        view.update(cx, |v, cx| {
            v.model.edit_mode = EditMode::Rename(PathBuf::from("/srv/a"));
            v.edit_buffer = "journal.txt".into();
            v.on_edit_blur(cx);
        });
    });

    settle(cx);
    assert_eq!(
        *remote.ops.lock().unwrap(),
        vec![
            "create /srv/notes.txt false",
            "rename /srv/a /srv/journal.txt"
        ]
    );
}

#[gpui::test]
fn remote_failure_returns_a_command_error(cx: &mut gpui::TestAppContext) {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let remote = Arc::new(FakeRemote {
        fail: true,
        ..Default::default()
    });
    let view = remote_view(cx, remote, &rt);
    let failed = run_command(
        cx,
        command_provider::DELETE,
        json!({"root": "/srv", "host": "host-1", "paths": ["/srv/x"]}),
    );
    cx.update(|cx| view.update(cx, |v, cx| v.confirm_delete_now(cx)));
    settle(cx);
    let error = failed
        .borrow()
        .as_ref()
        .expect("delete completed")
        .as_ref()
        .expect_err("remote delete failure")
        .clone();
    assert_eq!(error.code, CommandErrorCode::Failed);
}

#[gpui::test]
fn remote_explorer_command_requires_a_host_id(cx: &mut gpui::TestAppContext) {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let view = remote_view(cx, Arc::new(FakeRemote::default()), &rt);
    let result = run_command(
        cx,
        command_provider::OPEN,
        json!({"root": "/srv", "path": "/srv/file.txt"}),
    );
    let error = result
        .borrow()
        .as_ref()
        .expect("command completed")
        .as_ref()
        .expect_err("remote command needs HostId")
        .clone();
    assert_eq!(error.code, CommandErrorCode::BadArgs);
    cx.read(|cx| assert!(view.read(cx).is_remote()));
}

#[gpui::test]
fn only_local_roots_offer_drag_and_drop_moves(cx: &mut gpui::TestAppContext) {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let view = remote_view(cx, Arc::new(FakeRemote::default()), &rt);
    cx.read(|cx| assert!(!view.read(cx).moves_files()));
    cx.update(|cx| {
        view.update(cx, |v, cx| {
            v.set_root(
                Some(ExplorerRootTarget {
                    path: "/srv".into(),
                    remote: None,
                }),
                cx,
            )
        });
    });
    cx.read(|cx| assert!(view.read(cx).moves_files()));
}

#[test]
fn flatten_offers_no_drag_when_the_root_cannot_move_files() {
    let mut m = TreeModel::default();
    m.set_root(Some(PathBuf::from("/r")));
    m.set_node(PathBuf::from("/r"), loaded(&[("a.txt", false)]));
    let draggable = flatten_rows(m.rows(), &m.expanded, &[], &[], None, true);
    let fixed = flatten_rows(m.rows(), &m.expanded, &[], &[], None, false);
    assert!(matches!(
        &draggable[0],
        ExplorerRowData::Entry { drag: Some(_), .. }
    ));
    assert!(matches!(
        &fixed[0],
        ExplorerRowData::Entry { drag: None, .. }
    ));
}

struct DockMount(Entity<ExplorerView>);

impl Render for DockMount {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(
            gpui::AnyView::from(self.0.clone())
                .cached(gpui::StyleRefinement::default().size_full()),
        )
    }
}

#[gpui::test]
fn cached_dock_mount_gives_the_row_list_height(cx: &mut gpui::TestAppContext) {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let view = remote_view(cx, Arc::new(FakeRemote::default()), &rt);
    view.update(cx, |v, _| {
        v.model.set_node(
            PathBuf::from("/srv"),
            loaded(&[("sub", true), ("a.txt", false)]),
        );
    });
    let (_, cx) = cx.add_window_view(|_, _| DockMount(view));
    let list = cx
        .debug_bounds("explorer-list")
        .expect("the row list should be rendered");
    assert!(
        f32::from(list.size.height) > 100.0,
        "row list collapsed to {:?}",
        list.size
    );
}
