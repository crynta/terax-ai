use tauri::{PhysicalPosition, PhysicalRect, PhysicalSize};

// The state plugin can restore a position from before a taskbar or DPI change.
// Keep valid positions, including negative coordinates on secondary displays.
fn fit(
    mut bounds: PhysicalRect<i32, u32>,
    area: &PhysicalRect<i32, u32>,
) -> PhysicalRect<i32, u32> {
    let origin = area.position;
    bounds.size = PhysicalSize::new(
        bounds.size.width.min(area.size.width),
        bounds.size.height.min(area.size.height),
    );
    let right = origin
        .x
        .saturating_add_unsigned(area.size.width - bounds.size.width);
    let bottom = origin
        .y
        .saturating_add_unsigned(area.size.height - bounds.size.height);
    bounds.position = PhysicalPosition::new(
        bounds.position.x.clamp(origin.x, right),
        bounds.position.y.clamp(origin.y, bottom),
    );
    bounds
}

#[cfg(windows)]
pub(crate) fn fit_to_work_area(window: &tauri::WebviewWindow) -> tauri::Result<()> {
    if window.is_maximized()? || window.is_fullscreen()? {
        return Ok(());
    }
    let Some(monitor) = window.current_monitor()? else {
        return window.center();
    };
    let area = monitor.work_area();
    if area.size.width == 0 || area.size.height == 0 {
        return Ok(());
    }
    let bounds = PhysicalRect {
        position: window.outer_position()?,
        size: window.outer_size()?,
    };
    let target = fit(bounds, area);
    if target.size != bounds.size {
        window.set_size(target.size)?;
    }
    if target.position != bounds.position {
        window.set_position(target.position)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: i32, y: i32, w: u32, h: u32) -> PhysicalRect<i32, u32> {
        PhysicalRect {
            position: PhysicalPosition::new(x, y),
            size: PhysicalSize::new(w, h),
        }
    }

    #[test]
    fn preserves_a_valid_position_on_a_secondary_monitor() {
        let area = rect(-1920, -180, 1920, 1040);
        let saved = rect(-1400, -70, 900, 700);
        let target = fit(saved, &area);
        assert_eq!(target.position, saved.position);
        assert_eq!(target.size, saved.size);
    }

    #[test]
    fn respects_the_work_area_on_every_edge() {
        let area = rect(-1200, 40, 1200, 800);
        let upper = fit(rect(-1250, 8, 900, 700), &area);
        assert_eq!(upper.position, area.position);
        let lower = fit(rect(-850, 200, 900, 700), &area);
        assert_eq!(lower.position, PhysicalPosition::new(-900, 140));
        let larger = fit(rect(0, 0, 1500, 1100), &area);
        assert_eq!(larger.size, area.size);
        assert_eq!(larger.position, area.position);
    }
}
