//! Bounds on terminal grid dimensions accepted from clients.

use labonair_terminal_core::TermDimensions;

/// Widest grid a client may request. The shared host allocates the grid
/// eagerly, so the bound keeps one request from exhausting its memory; it is
/// far above any real window (a 4K display at a 6 px cell is ~640 columns).
pub const MAX_GRID_COLS: u16 = 2048;

/// Tallest grid a client may request; see [`MAX_GRID_COLS`].
pub const MAX_GRID_ROWS: u16 = 1024;

/// Validates client-requested dimensions and returns them as a grid size, with
/// zero treated as one cell.
pub fn grid_dims(cols: u16, rows: u16) -> Result<TermDimensions, String> {
    check(cols, rows)?;
    Ok(TermDimensions::new(
        usize::from(cols.max(1)),
        usize::from(rows.max(1)),
    ))
}

/// Rejects dimensions above [`MAX_GRID_COLS`] x [`MAX_GRID_ROWS`].
pub fn check(cols: u16, rows: u16) -> Result<(), String> {
    if cols > MAX_GRID_COLS || rows > MAX_GRID_ROWS {
        return Err(format!(
            "terminal size {cols}x{rows} exceeds the {MAX_GRID_COLS}x{MAX_GRID_ROWS} limit"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boundary_is_accepted_and_one_past_is_rejected() {
        assert!(grid_dims(MAX_GRID_COLS, MAX_GRID_ROWS).is_ok());
        assert!(check(MAX_GRID_COLS + 1, 24).is_err());
        assert!(check(80, MAX_GRID_ROWS + 1).is_err());
        assert!(check(u16::MAX, u16::MAX).is_err());
    }

    #[test]
    fn zero_is_one_cell() {
        let dims = grid_dims(0, 0).unwrap();
        assert_eq!((dims.columns, dims.screen_lines), (1, 1));
    }
}
