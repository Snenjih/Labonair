use super::*;
use labonair_terminal_host::limits::{MAX_GRID_COLS, MAX_GRID_ROWS};

#[tokio::test]
async fn grid_dimensions_beyond_the_limits_are_rejected_at_every_entry_point() {
    let host = Harness::start().await;
    let mut client = host.client().await;
    let id = client.create(sh()).await;
    client.attach(id, MAX_GRID_COLS, MAX_GRID_ROWS).await;
    let too_wide = MAX_GRID_COLS + 1;
    let too_tall = MAX_GRID_ROWS + 1;

    for (cols, rows) in [(too_wide, 24), (80, too_tall), (u16::MAX, u16::MAX)] {
        let mut oversized = sh();
        oversized.cols = cols;
        oversized.rows = rows;
        client
            .send(Message::CreateSession {
                req_id: 7,
                id: None,
                options: oversized,
                colors: None,
            })
            .await;
        let error = client
            .wait_msg(|m| matches!(m, Message::Created { .. } | Message::Error { .. }))
            .await;
        assert!(
            matches!(
                error,
                Message::Error {
                    kind: ErrorKind::Rejected,
                    req_id: Some(7),
                    ..
                }
            ),
            "create {cols}x{rows}: {error:?}"
        );

        client
            .send(Message::Resize {
                session: id,
                cols,
                rows,
            })
            .await;
        let error = client
            .wait_msg(|m| matches!(m, Message::Error { .. }))
            .await;
        assert!(
            matches!(
                error,
                Message::Error {
                    kind: ErrorKind::Rejected,
                    session: Some(s),
                    ..
                } if s == id
            ),
            "resize {cols}x{rows}: {error:?}"
        );

        client
            .send(Message::Attach {
                session: id,
                cols,
                rows,
                attachment_id: TerminalAttachmentId::new(),
            })
            .await;
        let error = client
            .wait_msg(|m| matches!(m, Message::Error { .. }))
            .await;
        assert!(
            matches!(
                error,
                Message::Error {
                    kind: ErrorKind::Rejected,
                    ..
                }
            ),
            "attach {cols}x{rows}: {error:?}"
        );
    }

    let mut boundary = sh();
    boundary.cols = MAX_GRID_COLS;
    boundary.rows = MAX_GRID_ROWS;
    client.create(boundary).await;
    host.shutdown().await;
}
