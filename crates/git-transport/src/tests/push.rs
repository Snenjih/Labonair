use super::*;

#[tokio::test]
async fn push_force_with_lease_updates_a_diverged_remote_branch() {
    use std::path::Path;

    let dir = make_temp_repo("force_push");
    let remote = dir.with_extension("remote.git");
    let remote_work = dir.with_extension("remote_work");
    let remote_string = remote.to_string_lossy().into_owned();
    let path = dir.to_string_lossy().into_owned();
    let run = |cwd: &Path, args: &[&str]| {
        let output = std::process::Command::new("git")
            .args(args)
            .current_dir(cwd)
            .output()
            .unwrap_or_else(|error| panic!("failed to run git {args:?}: {error}"));
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    };

    run(&dir, &["branch", "-M", "main"]);
    write_file(&dir, "base.txt", "base\n");
    run(&dir, &["add", "."]);
    run(&dir, &["commit", "-q", "-m", "base"]);
    run(&dir, &["init", "--bare", "-q", &remote_string]);
    run(
        &dir,
        &[
            "--git-dir",
            &remote_string,
            "symbolic-ref",
            "HEAD",
            "refs/heads/main",
        ],
    );
    run(&dir, &["remote", "add", "origin", &remote_string]);
    run(&dir, &["push", "-u", "origin", "main"]);

    let _ = std::fs::remove_dir_all(&remote_work);
    let remote_work_string = remote_work.to_string_lossy().into_owned();
    run(&dir, &["clone", "-q", &remote_string, &remote_work_string]);
    run(&remote_work, &["config", "user.email", "test@example.com"]);
    run(&remote_work, &["config", "user.name", "Test"]);
    write_file(&remote_work, "remote.txt", "remote\n");
    run(&remote_work, &["add", "."]);
    run(&remote_work, &["commit", "-q", "-m", "remote change"]);
    run(&remote_work, &["push", "origin", "main"]);

    write_file(&dir, "local.txt", "local\n");
    run(&dir, &["add", "."]);
    run(&dir, &["commit", "-q", "-m", "local change"]);

    let app = test_capabilities();
    let rejected = git_push(
        path.clone(),
        Some("origin".into()),
        Some("main".into()),
        false,
        None,
        &app.ssh,
        app.events.clone(),
    )
    .await;
    assert!(rejected.is_err(), "a normal push must reject divergence");

    git_fetch(
        path.clone(),
        Some("origin".into()),
        None,
        &app.ssh,
        app.events.clone(),
    )
    .await
    .expect("fetch the latest lease target");
    git_push(
        path,
        Some("origin".into()),
        Some("main".into()),
        true,
        None,
        &app.ssh,
        app.events,
    )
    .await
    .expect("force push with lease");

    let local_head = git_output(&dir, &["rev-parse", "HEAD"]);
    let remote_head = std::process::Command::new("git")
        .args(["--git-dir", &remote_string, "rev-parse", "refs/heads/main"])
        .output()
        .expect("read remote branch")
        .stdout;
    assert_eq!(
        local_head.trim(),
        String::from_utf8_lossy(&remote_head).trim()
    );

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&remote);
    let _ = std::fs::remove_dir_all(&remote_work);
}
