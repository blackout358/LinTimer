//! Color mapping and small text helpers shared by the rendering code.

use eframe::egui::Color32;
use livesplit_core::settings::SemanticColor;

pub fn semantic_color(color: SemanticColor) -> Color32 {
    match color {
        SemanticColor::AheadGainingTime => Color32::from_rgb(0, 230, 95),
        SemanticColor::AheadLosingTime => Color32::from_rgb(140, 225, 140),
        SemanticColor::BehindGainingTime => Color32::from_rgb(235, 140, 110),
        SemanticColor::BehindLosingTime => Color32::from_rgb(255, 60, 60),
        SemanticColor::BestSegment => Color32::from_rgb(255, 215, 0),
        SemanticColor::PersonalBest => Color32::from_rgb(75, 200, 255),
        SemanticColor::Paused => Color32::from_gray(160),
        SemanticColor::NotRunning => Color32::from_gray(180),
        SemanticColor::Default => Color32::from_gray(240),
    }
}

pub fn join_title_line<T: AsRef<str>>(candidates: &[T]) -> String {
    candidates
        .last()
        .map(|s| s.as_ref().to_string())
        .unwrap_or_default()
}
