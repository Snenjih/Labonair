# ADR 0016: One confirmation dialog

## Status

Accepted

## Context

Destructive actions (delete files, close a running session, stop the server) were confirmed by several hand-built dialogs and click-twice buttons that looked and behaved differently, and the Settings window needs the same confirmation as the app.

## Decision

1. `labonair_ui_kit::confirm_dialog` is the only confirmation surface: a title, an explanation and two equal buttons, with `ConfirmTone::Destructive` (error-tinted) or `Neutral` for the confirm button. `ConfirmPrompt` carries the copy.
   A decision with more than two answers (the project trust prompt: Not Now, Don't Trust, Trust Project) uses `choice_dialog` with a `ChoicePrompt`: title, an optional `detail` line (a path, a host), the explanation and one equal button per `Choice`, each with its own `ButtonVariant`. `confirm_dialog` is `choice_dialog` with a cancel and a confirm choice. An owner that wants Escape passes a `ChoiceDismiss` with its focus handle. Every dialog has one layout, so spacing and button sizes are identical.
2. The command that needs the confirmation owns it: the owner keeps the pending state and the decision, the kit only draws, and the command's task waits for the decision. Confirmation never changes state by itself. A declined dialog ends the task with `cancelled`, which front ends do not report. Only `Actor::User` sees the dialog; automation gets `confirmation_required` or passes `force` (ADR 0005).
3. A view hosted by the app mounts the overlay in its own root. A view embedded in a larger surface (an inline Settings section) uses `confirm_dialog_floating`/`window_overlay`, which lift the overlay to the window layer.
4. The Settings window shows confirmations in the Settings window, the app in the app window; no confirmation crosses windows.
5. `scripts/lint-repo.py` rule R23 rejects a destructive button inside a hand-built dialog.
