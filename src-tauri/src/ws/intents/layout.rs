//! Panel divider intents: `SetPanelSplit` and `ResetPanelWidths`.
//!
//! The backend owns the split position. It snaps and clamps every request, so
//! clients render exactly the `splitPercent` they receive.

use serde_json::Value;

use crate::state::settings::{snap_panel_split, DEFAULT_PANEL_SPLIT_PERCENT};
use crate::ws::protocol::{now, ServerMessage};
use crate::ws::runtime::{save_session, IntentContext};

pub(crate) async fn handle(name: &str, args: &Value, ctx: &mut IntentContext<'_>) {
    match name {
        "SetPanelSplit" => {
            let Some(percent) = args.get("percent").and_then(Value::as_f64) else {
                return;
            };
            apply_split(ctx, percent.round() as i64).await;
        }
        "ResetPanelWidths" => apply_split(ctx, i64::from(DEFAULT_PANEL_SPLIT_PERCENT)).await,
        _ => {}
    }
}

async fn apply_split(ctx: &mut IntentContext<'_>, requested: i64) {
    let changed = {
        let mut state_guard = ctx.state.lock().await;
        let split = snap_panel_split(requested, state_guard.settings.general.panel_min_width_percent);
        let changed = split != state_guard.panel_split_percent;
        state_guard.panel_split_percent = split;
        changed
    };
    if changed {
        publish_split(ctx).await;
    }
}

/// Persist the current split and tell every GUI client.
pub(crate) async fn publish_split(ctx: &mut IntentContext<'_>) {
    let (split, gui_senders) = {
        let state_guard = ctx.state.lock().await;
        (state_guard.panel_split_percent, state_guard.gui_senders.clone())
    };
    save_session(ctx.state, ctx.app_handle).await;
    let patch = ServerMessage::StatePatch {
        timestamp: now(),
        domain: "layout".to_string(),
        entity_id: None,
        version: 0,
        patch: serde_json::json!({ "splitPercent": split }),
    };
    for sender in &gui_senders {
        let _ = sender.send(patch.clone()).await;
    }
    let _ = ctx.tx.send(patch).await;
}

#[cfg(test)]
mod tests {
    use crate::state::settings::{normalize_panel_min_width, snap_panel_split};

    #[test]
    fn split_snaps_to_five_percent_steps() {
        assert_eq!(snap_panel_split(52, 25), 50);
        assert_eq!(snap_panel_split(53, 25), 55);
        assert_eq!(snap_panel_split(57, 25), 55);
        assert_eq!(snap_panel_split(58, 25), 60);
    }

    #[test]
    fn split_respects_minimum_width_on_both_sides() {
        assert_eq!(snap_panel_split(0, 25), 25);
        assert_eq!(snap_panel_split(-40, 25), 25);
        assert_eq!(snap_panel_split(100, 25), 75);
        assert_eq!(snap_panel_split(90, 10), 90);
        assert_eq!(snap_panel_split(95, 10), 90);
    }

    #[test]
    fn minimum_width_is_snapped_and_bounded() {
        assert_eq!(normalize_panel_min_width(0), 10);
        assert_eq!(normalize_panel_min_width(27), 25);
        assert_eq!(normalize_panel_min_width(28), 30);
        assert_eq!(normalize_panel_min_width(80), 45);
    }

    #[test]
    fn split_clamp_normalizes_a_bad_minimum() {
        // A hand-edited minimum of 60 would otherwise invert the range.
        assert_eq!(snap_panel_split(50, 60), 50);
        assert_eq!(snap_panel_split(0, 60), 45);
    }
}
