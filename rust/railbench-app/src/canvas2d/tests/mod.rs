use super::*;
use crate::catalog::{builtin_catalogs, create_piece, find_entry};
use railbench_core::types::Transform;

fn make_layout_with_pieces(pieces: Vec<TrackPiece>) -> Layout {
    Layout {
        name: "CanvasTest".into(),
        scale: "H0".into(),
        pieces,
        models: None,
        feed_voltage: None,
        catenary_feed_voltage: None,
        catenary_circuit_mode: None,
        loco_current_ma: None,
        loco_count: None,
        train_current_amps: None,
        turnout_lantern_current_ma: None,
        turnout_decoder_current_ma: None,
        layers: None,
        active_layer_id: None,
        baseboard: None,
        baseboards: None,
        terrain_field: None,
        simulation: None,
        background_image: None,
    }
}


mod cache_and_snapping;
mod editing_and_terrain;
mod overlap_picker;

#[test]
fn camera_zoom_at_keeps_anchor_fixed_and_clamps() {
    let rect = Rect::from_min_size(Pos2::new(100.0, 50.0), EguiVec2::new(800.0, 600.0));
    let anchor = Pos2::new(340.0, 290.0);
    let mut cam = Camera2D::default();
    let world_before = cam.screen_to_world(rect, anchor);

    cam.zoom_at(rect, anchor, 1.5);
    let world_after = cam.screen_to_world(rect, anchor);
    assert!((world_after.x - world_before.x).abs() < 1e-3);
    assert!((world_after.y - world_before.y).abs() < 1e-3);

    cam.zoom_at(rect, anchor, 1e6);
    assert_eq!(cam.zoom, 15.0);
    cam.zoom_at(rect, anchor, 1e-6);
    assert_eq!(cam.zoom, 0.04);

    let offset_at_min = cam.offset;
    cam.zoom_at(rect, anchor, 0.5);
    assert_eq!(cam.offset, offset_at_min);
    cam.zoom_at(rect, anchor, 0.0);
    assert_eq!(cam.zoom, 0.04);
    cam.zoom_at(rect, anchor, f32::NAN);
    assert_eq!(cam.zoom, 0.04);
}
