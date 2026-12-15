//! Notifications-owned command contributions.

use std::rc::Rc;

use gpui::Task;
use labonair_commands::{Commands, Handler};
use labonair_commands_core::{
    Access, ArgKind, ArgSpec, CommandDescriptor, CommandError, CommandId, CommandRegistryError,
    ResultSchema, Scope,
};
use serde_json::{json, Value};

use crate::{notification_center, Notification};

pub const PUSH: CommandId = CommandId::new("notification::Push");

pub fn push_descriptor() -> CommandDescriptor {
    CommandDescriptor::new(PUSH, "Push Notification", "Automation")
        .without_palette_row()
        .with_arg(ArgSpec::required(
            "title",
            ArgKind::String,
            "Notification title",
        ))
        .with_arg(ArgSpec::required(
            "body",
            ArgKind::String,
            "Notification body",
        ))
        .with_arg(ArgSpec::optional(
            "level",
            ArgKind::String,
            "Notification level: info, warning, or error",
        ))
        .with_access(Access::Change)
        .with_scope(Scope::App)
        .with_result(ResultSchema::object([("shown", ResultSchema::boolean())]))
}

pub fn register_commands(commands: &mut Commands) -> Result<(), CommandRegistryError> {
    let push: Handler = Rc::new(|call, cx| {
        let Some(title) = call.args.get("title").and_then(Value::as_str) else {
            return Task::ready(Err(CommandError::bad_args("`title` must be a string")));
        };
        let Some(body) = call.args.get("body").and_then(Value::as_str) else {
            return Task::ready(Err(CommandError::bad_args("`body` must be a string")));
        };
        let title_length = title.chars().count();
        if title.trim().is_empty() || title_length > 256 {
            return Task::ready(Err(CommandError::bad_args(
                "`title` must be 1 to 256 characters",
            )));
        }
        if body.chars().count() > 4096 {
            return Task::ready(Err(CommandError::bad_args(
                "`body` must be at most 4096 characters",
            )));
        }
        let notification = match call.args.get("level").and_then(Value::as_str) {
            None | Some("info") => Notification::info(title.to_owned(), body.to_owned()),
            Some("warning") => Notification::warning(title.to_owned(), body.to_owned()),
            Some("error") => Notification::error(title.to_owned(), body.to_owned()),
            Some(_) => {
                return Task::ready(Err(CommandError::bad_args(
                    "`level` must be info, warning, or error",
                )))
            }
        };
        notification_center(cx).update(cx, |center, cx| center.push(notification, cx));
        Task::ready(Ok(json!({"shown": true})))
    });
    commands.register(push_descriptor(), push)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;
    use labonair_commands::{dispatch, CommandServices};
    use labonair_commands_core::{Actor, CommandTarget};
    use serde_json::json;

    fn setup(cx: &mut TestAppContext) {
        cx.update(|cx| {
            crate::init(cx);
            let mut commands = Commands::default();
            register_commands(&mut commands).expect("register notification command");
            cx.set_global(commands);
            cx.set_global(CommandServices::default());
        });
    }

    fn invoke(cx: &mut TestAppContext, args: Value) -> labonair_commands_core::CommandResult {
        let (sender, receiver) = std::sync::mpsc::channel();
        cx.update(|cx| {
            let task = dispatch(cx, PUSH, args, Actor::User, CommandTarget::default());
            cx.spawn(async move |_| {
                let _ = sender.send(task.await);
            })
            .detach();
        });
        cx.run_until_parked();
        receiver.try_recv().expect("notification command answered")
    }

    #[gpui::test]
    fn notification_push_with_a_title_over_256_chars_is_bad_args(cx: &mut TestAppContext) {
        setup(cx);
        let result = invoke(cx, json!({"title": "x".repeat(257), "body": "body"}));
        assert_eq!(
            result.expect_err("oversized title rejected").code,
            labonair_commands_core::CommandErrorCode::BadArgs
        );
    }

    #[gpui::test]
    fn notification_push_shows_a_notification(cx: &mut TestAppContext) {
        setup(cx);
        assert_eq!(
            invoke(
                cx,
                json!({"title": "Build complete", "body": "Tests passed", "level": "info"}),
            )
            .expect("notification shown"),
            json!({"shown": true})
        );
        cx.update(|cx| {
            let notifications = notification_center(cx).read(cx).snapshots();
            assert_eq!(notifications.len(), 1);
            assert_eq!(notifications[0].title.as_ref(), "Build complete");
            assert_eq!(notifications[0].body.as_ref(), "Tests passed");
        });
    }
}
