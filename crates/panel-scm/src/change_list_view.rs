// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! Rendering of one change-list entry inside the virtualised list.

use crate::change_list::{GitListEntry, Section};
use crate::chrome::WidthClass;
use crate::git_change_row::{git_change_row, StageState};
use crate::git_text::{dir_prefix, short_path};
use crate::{GitPanelView, Selected};
use gpui::{
    div, px, App, ClickEvent, Entity, IntoElement, MouseDownEvent, ParentElement, Pixels,
    SharedString, StatefulInteractiveElement, Styled,
};
use labonair_ui_kit::{
    checkbox, disclosure, file_icon_path, icon_button_builder, ButtonSize, IconName, Palette,
};

/// Tint for a status letter (independent of the staging checkbox).
fn status_color(letter: char, c: Palette, modified: gpui::Hsla) -> gpui::Hsla {
    match letter {
        'A' | '?' => c.success,
        'D' => c.error,
        'M' | 'R' | 'C' => modified,
        'U' => c.warning,
        _ => c.muted,
    }
}

/// Render one [`GitListEntry`] into an element. Free function so it can run
/// inside the `uniform_list` render closure (only `&mut Window, &mut App`);
/// every handler goes through `view.update(..)`.
pub(crate) fn git_list_element(
    entry: &GitListEntry,
    c: Palette,
    modified: gpui::Hsla,
    row_h: Pixels,
    width: WidthClass,
    view: &Entity<GitPanelView>,
    cx: &App,
) -> gpui::AnyElement {
    match entry {
        GitListEntry::EmptyState => div()
            .flex()
            .items_center()
            .h(row_h)
            .px(px(12.0))
            .text_size(c.text(11.0))
            .text_color(c.muted)
            .child(SharedString::from("No changes"))
            .into_any_element(),
        GitListEntry::SectionHeader {
            section,
            title,
            count,
            stage,
            collapsed,
        } => {
            let section = *section;
            let key = section as u8;
            let v = view.clone();
            let label = format!("{title} ({count})");
            let stage_v = view.clone();
            let stage_checkbox = checkbox(("git-sec-cb", key as u64), c, stage.is_checked())
                .on_click(move |want_staged: &bool, _w, cx| {
                    let want_staged = *want_staged;
                    stage_v.update(cx, |this, cx| this.stage_section(section, want_staged, cx));
                });
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .h(row_h)
                .px(px(8.0))
                .child(
                    disclosure(
                        SharedString::from(format!("git-sec-{title}")),
                        SharedString::from(label),
                        *collapsed,
                        c.muted,
                        c.muted,
                    )
                    .flex_1()
                    .text_size(c.text(11.0))
                    .on_click(move |_: &ClickEvent, _w, cx| {
                        v.update(cx, |this, cx| {
                            if this.collapsed.contains(&key) {
                                this.collapsed.remove(&key);
                            } else {
                                this.collapsed.insert(key);
                            }
                            cx.notify();
                        });
                    }),
                )
                .child(stage_checkbox)
                .into_any_element()
        }
        GitListEntry::Directory {
            section,
            path,
            name,
            depth,
            stage,
            collapsed,
            paths,
        } => {
            let section = *section;
            let dir_path = path.clone();
            let toggle_v = view.clone();
            let toggle_paths = paths.clone();
            let coll_v = view.clone();
            git_change_row(
                SharedString::from(format!("git-dir-{}-{path}", section as u8)),
                c,
                *stage,
                SharedString::from(name.clone()),
            )
            .depth(*depth)
            .icon(if *collapsed {
                IconName::Folder
            } else {
                IconName::FolderOpen
            })
            .tooltip(SharedString::from(path.clone()))
            .on_toggle_stage(move |want_staged: &bool, _w, cx| {
                let want_staged = *want_staged;
                let paths = toggle_paths.clone();
                toggle_v.update(cx, |this, cx| {
                    if want_staged {
                        this.dispatch_stage_paths(paths.clone(), cx);
                    } else {
                        this.dispatch_unstage_paths(paths.clone(), cx);
                    }
                });
            })
            .on_click(move |_: &ClickEvent, _w, cx| {
                let dir_path = dir_path.clone();
                coll_v.update(cx, |this, cx| {
                    if this.dir_collapsed.contains(&dir_path) {
                        this.dir_collapsed.remove(&dir_path);
                    } else {
                        this.dir_collapsed.insert(dir_path.clone());
                    }
                    cx.notify();
                });
            })
            .into_any_element()
        }
        GitListEntry::File {
            section,
            path,
            depth,
            letter,
            staged,
            untracked,
            selected,
        } => {
            let section = *section;
            let letter = *letter;
            let lc = status_color(letter, c, modified);
            let stage = if *staged {
                StageState::Staged
            } else {
                StageState::Unstaged
            };
            let id = format!("git-file-{}-{}", section as u8, path);
            let can_discard = matches!(section, Section::Unstaged | Section::Conflicts);

            let actions = can_discard.then(|| {
                let v = view.clone();
                let p = path.clone();
                icon_button_builder(
                    SharedString::from(format!("discard-{id}")),
                    c,
                    IconName::RotateCw,
                )
                .size(ButtonSize::IconXs)
                .icon_color(c.error)
                .tooltip("Discard changes")
                .render()
                .on_click(move |_: &ClickEvent, _w, cx| {
                    cx.stop_propagation();
                    v.update(cx, |this, cx| this.dispatch_discard(p.clone(), cx));
                })
            });

            let sel = Selected {
                path: path.clone(),
                staged: *staged,
                untracked: *untracked,
            };
            let click_v = view.clone();
            let menu_v = view.clone();
            let menu_p = path.clone();
            let toggle_v = view.clone();
            let toggle_p = path.clone();

            let mut row = git_change_row(
                SharedString::from(id),
                c,
                stage,
                SharedString::from(short_path(path)),
            )
            .depth(*depth)
            .selected(*selected)
            .tooltip(SharedString::from(path.clone()))
            .on_toggle_stage(move |want_staged: &bool, _w, cx| {
                let want_staged = *want_staged;
                toggle_v.update(cx, |this, cx| {
                    if want_staged {
                        this.dispatch_stage_paths(vec![toggle_p.clone()], cx);
                    } else {
                        this.dispatch_unstage_paths(vec![toggle_p.clone()], cx);
                    }
                });
            })
            .on_click(move |_: &ClickEvent, _w, cx| {
                click_v.update(cx, |this, cx| this.select_file(sel.clone(), cx));
            })
            .on_secondary_down(move |ev: &MouseDownEvent, _w, cx| {
                menu_v.update(cx, |this, cx| {
                    this.file_menu = Some((menu_p.clone(), section, ev.position));
                    cx.notify();
                });
            });
            let (file_icon, color_icons) = {
                let it = view.read(cx).theme.read(cx).icon_theme();
                (file_icon_path(it, &short_path(path)), it.color_icons)
            };
            if !width.is_narrow() {
                row = row.secondary(SharedString::from(dir_prefix(path)));
            }
            row = row
                .icon_path(Some(file_icon))
                .color_icon(color_icons)
                .status(letter.to_string(), lc);
            if let Some(a) = actions {
                row = row.actions(a);
            }
            row.into_any_element()
        }
    }
}
