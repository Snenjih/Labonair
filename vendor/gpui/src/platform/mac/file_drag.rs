// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (C) 2026 Snenjih

//! macOS outgoing file drags: `NSDraggingItem`s backed by file URLs
//! (existing files) or `NSFilePromiseProvider`s (files written on demand).

use super::ns_string;
use crate::{
    FileDragError, FileDragItem, FileDragRequest, FilePromiseKind, FilePromiseProvider,
    LocalFileDragItem,
};
use block::Block;
use cocoa::{
    base::{id, nil},
    foundation::{NSArray, NSPoint, NSRect, NSSize, NSString},
};
use objc::{
    class,
    declare::ClassDecl,
    msg_send,
    rc::StrongPtr,
    runtime::{Class, Object, Protocol, Sel},
    sel, sel_impl,
};
use parking_lot::Mutex;
use std::{
    ffi::{CStr, c_void},
    panic::{AssertUnwindSafe, catch_unwind},
    path::Path,
    sync::OnceLock,
};

const NS_DRAG_OPERATION_COPY: usize = 1;
const NS_EVENT_TYPE_LEFT_MOUSE_DOWN: usize = 1;
const NS_EVENT_TYPE_RIGHT_MOUSE_DOWN: usize = 3;
const NS_EVENT_TYPE_LEFT_MOUSE_DRAGGED: usize = 6;
const NS_EVENT_TYPE_RIGHT_MOUSE_DRAGGED: usize = 7;
const DELEGATE_STATE_IVAR: &str = "labonairPromiseState";
const ICON_SIZE: f64 = 32.0;

struct PromiseState {
    file_name: String,
    provider: Mutex<Option<FilePromiseProvider>>,
}

fn content_type(kind: FilePromiseKind) -> &'static str {
    match kind {
        FilePromiseKind::File => "public.data",
        FilePromiseKind::Directory => "public.folder",
    }
}

/// Begins a drag session on `view` using the event currently being handled.
///
/// # Safety
/// `view` must be a live `NSView` and the call must run on the main thread.
pub(super) unsafe fn start(view: id, request: FileDragRequest) -> Result<(), FileDragError> {
    unsafe {
        let app: id = msg_send![class!(NSApplication), sharedApplication];
        let event: id = msg_send![app, currentEvent];
        if event == nil {
            return Err(FileDragError::NoMouseEvent);
        }
        let event_type: usize = msg_send![event, type];
        if !matches!(
            event_type,
            NS_EVENT_TYPE_LEFT_MOUSE_DOWN
                | NS_EVENT_TYPE_RIGHT_MOUSE_DOWN
                | NS_EVENT_TYPE_LEFT_MOUSE_DRAGGED
                | NS_EVENT_TYPE_RIGHT_MOUSE_DRAGGED
        ) {
            return Err(FileDragError::NoMouseEvent);
        }

        let window_location: NSPoint = msg_send![event, locationInWindow];
        let origin: NSPoint = msg_send![view, convertPoint: window_location fromView: nil];

        let mut dragging_items = Vec::new();
        for (index, item) in request.into_items().into_iter().enumerate() {
            let (writer, icon) = match item {
                FileDragItem::Local(local) => local_writer(&local),
                FileDragItem::Promise(promise) => {
                    let (file_name, kind, provider) = promise.into_parts();
                    promise_writer(file_name, kind, provider)
                }
            };
            let offset = index as f64 * 4.0;
            let frame = NSRect::new(
                NSPoint::new(
                    origin.x - ICON_SIZE / 2.0 + offset,
                    origin.y - ICON_SIZE / 2.0 - offset,
                ),
                NSSize::new(ICON_SIZE, ICON_SIZE),
            );
            let dragging_item: id = msg_send![class!(NSDraggingItem), alloc];
            let dragging_item: id = msg_send![dragging_item, initWithPasteboardWriter: *writer];
            let _: () = msg_send![dragging_item, setDraggingFrame: frame contents: *icon];
            dragging_items.push(StrongPtr::new(dragging_item));
        }

        let raw_items: Vec<id> = dragging_items.iter().map(|item| **item).collect();
        let array = NSArray::arrayWithObjects(nil, &raw_items);
        let _: id = msg_send![view, beginDraggingSessionWithItems: array event: event source: drag_source()];
        Ok(())
    }
}

unsafe fn local_writer(item: &LocalFileDragItem) -> (StrongPtr, StrongPtr) {
    unsafe {
        let path = ns_string(&item.path().to_string_lossy());
        let url: id = msg_send![class!(NSURL), fileURLWithPath: path];
        let workspace: id = msg_send![class!(NSWorkspace), sharedWorkspace];
        let icon: id = msg_send![workspace, iconForFile: path];
        (StrongPtr::retain(url), StrongPtr::retain(icon))
    }
}

unsafe fn promise_writer(
    file_name: String,
    kind: FilePromiseKind,
    provider: FilePromiseProvider,
) -> (StrongPtr, StrongPtr) {
    unsafe {
        let state = Box::new(PromiseState {
            file_name,
            provider: Mutex::new(Some(provider)),
        });
        let delegate: id = msg_send![promise_delegate_class(), alloc];
        let delegate: id = msg_send![delegate, init];
        (*delegate).set_ivar(DELEGATE_STATE_IVAR, Box::into_raw(state) as *mut c_void);

        let uti = ns_string(content_type(kind));
        let promise: id = msg_send![class!(NSFilePromiseProvider), alloc];
        let promise: id = msg_send![promise, initWithFileType: uti delegate: delegate];
        // The provider holds its delegate weakly; userInfo keeps it alive for the session.
        let _: () = msg_send![promise, setUserInfo: delegate];
        let _: () = msg_send![delegate, release];

        let workspace: id = msg_send![class!(NSWorkspace), sharedWorkspace];
        let icon: id = msg_send![workspace, iconForFileType: uti];
        (StrongPtr::new(promise), StrongPtr::retain(icon))
    }
}

fn promise_delegate_class() -> &'static Class {
    static CLASS: OnceLock<usize> = OnceLock::new();
    let ptr = *CLASS.get_or_init(|| {
        let mut decl = ClassDecl::new("LabonairFilePromiseDelegate", class!(NSObject))
            .expect("LabonairFilePromiseDelegate is declared once");
        decl.add_ivar::<*mut c_void>(DELEGATE_STATE_IVAR);
        if let Some(protocol) = Protocol::get("NSFilePromiseProviderDelegate") {
            decl.add_protocol(protocol);
        }
        unsafe {
            decl.add_method(
                sel!(filePromiseProvider:fileNameForType:),
                file_name_for_type as extern "C" fn(&Object, Sel, id, id) -> id,
            );
            decl.add_method(
                sel!(filePromiseProvider:writePromiseToURL:completionHandler:),
                write_promise as extern "C" fn(&Object, Sel, id, id, id),
            );
            decl.add_method(
                sel!(operationQueueForFilePromiseProvider:),
                promise_queue as extern "C" fn(&Object, Sel, id) -> id,
            );
            decl.add_method(
                sel!(dealloc),
                dealloc_delegate as extern "C" fn(&Object, Sel),
            );
        }
        decl.register() as *const Class as usize
    });
    unsafe { &*(ptr as *const Class) }
}

unsafe fn promise_state(delegate: &Object) -> &PromiseState {
    unsafe { &*(*delegate.get_ivar::<*mut c_void>(DELEGATE_STATE_IVAR) as *const PromiseState) }
}

extern "C" fn file_name_for_type(this: &Object, _: Sel, _provider: id, _file_type: id) -> id {
    let state = unsafe { promise_state(this) };
    unsafe { ns_string(&state.file_name) }
}

extern "C" fn write_promise(this: &Object, _: Sel, _provider: id, url: id, completion: id) {
    let state = unsafe { promise_state(this) };
    let destination = unsafe {
        let path: id = msg_send![url, path];
        let bytes = path.UTF8String();
        Path::new(&*CStr::from_ptr(bytes).to_string_lossy()).to_path_buf()
    };
    let result = match state.provider.lock().take() {
        Some(provider) => catch_unwind(AssertUnwindSafe(|| provider(&destination)))
            .unwrap_or_else(|_| Err("file promise provider panicked".to_string())),
        None => Err("file promise was already fulfilled".to_string()),
    };
    unsafe {
        let error: id = match result {
            Ok(()) => nil,
            Err(message) => {
                let key = ns_string("NSLocalizedDescription");
                let info: id = msg_send![class!(NSDictionary), dictionaryWithObject: ns_string(&message) forKey: key];
                msg_send![class!(NSError), errorWithDomain: ns_string("Labonair") code: 1isize userInfo: info]
            }
        };
        let block = &*(completion as *const Block<(id,), ()>);
        block.call((error,));
    }
}

extern "C" fn promise_queue(_: &Object, _: Sel, _provider: id) -> id {
    static QUEUE: OnceLock<usize> = OnceLock::new();
    *QUEUE.get_or_init(|| unsafe {
        let queue: id = msg_send![class!(NSOperationQueue), new];
        queue as usize
    }) as id
}

extern "C" fn dealloc_delegate(this: &Object, _: Sel) {
    unsafe {
        let state = *this.get_ivar::<*mut c_void>(DELEGATE_STATE_IVAR) as *mut PromiseState;
        if !state.is_null() {
            drop(Box::from_raw(state));
        }
        let _: () = msg_send![super(this, class!(NSObject)), dealloc];
    }
}

fn drag_source() -> id {
    static SOURCE: OnceLock<usize> = OnceLock::new();
    *SOURCE.get_or_init(|| unsafe {
        let mut decl = ClassDecl::new("LabonairFileDragSource", class!(NSObject))
            .expect("LabonairFileDragSource is declared once");
        if let Some(protocol) = Protocol::get("NSDraggingSource") {
            decl.add_protocol(protocol);
        }
        decl.add_method(
            sel!(draggingSession:sourceOperationMaskForDraggingContext:),
            source_operation_mask as extern "C" fn(&Object, Sel, id, isize) -> usize,
        );
        let class = decl.register();
        let source: id = msg_send![class, new];
        source as usize
    }) as id
}

extern "C" fn source_operation_mask(_: &Object, _: Sel, _session: id, _context: isize) -> usize {
    NS_DRAG_OPERATION_COPY
}
