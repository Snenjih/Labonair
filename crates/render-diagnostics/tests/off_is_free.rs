// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! With both modes off, a probe must not allocate: it sits in every render.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use labonair_render_diagnostics::RenderDiagnostics;

struct Counting;

thread_local! {
    static ALLOCATIONS: Cell<usize> = const { Cell::new(0) };
}

// SAFETY: forwards every call to `System`; the counter is a const-initialised
// thread-local, so counting never allocates.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.with(|count| count.set(count.get() + 1));
        System.alloc(layout)
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        System.dealloc(ptr, layout)
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

#[test]
fn a_probe_with_diagnostics_off_does_not_allocate() {
    let diagnostics = RenderDiagnostics::new();
    let before = ALLOCATIONS.with(Cell::get);
    for _ in 0..1000 {
        let probe = diagnostics.begin("view", || true);
        assert!(probe.flash_layer().is_none());
    }
    assert_eq!(ALLOCATIONS.with(Cell::get), before);
}

#[test]
fn a_probe_with_the_overlay_on_does_allocate_so_the_counter_works() {
    let diagnostics = RenderDiagnostics::new();
    diagnostics.set_modes(true, false);
    let before = ALLOCATIONS.with(Cell::get);
    drop(diagnostics.begin("view", || true));
    assert!(ALLOCATIONS.with(Cell::get) > before);
}
