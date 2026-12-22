//! Paul Tol, Colour schemes, figures 1 and 5.
//! https://sronpersonalpages.nl/~pault/
use egui::Color32;
use serde::{Deserialize, Serialize};
use std::cell::Cell;

const BRIGHT: [Color32; 7] = [
    Color32::from_rgb(0x44, 0x77, 0xaa),
    Color32::from_rgb(0xee, 0x66, 0x77),
    Color32::from_rgb(0x22, 0x88, 0x33),
    Color32::from_rgb(0xcc, 0xbb, 0x44),
    Color32::from_rgb(0x66, 0xcc, 0xee),
    Color32::from_rgb(0xaa, 0x33, 0x77),
    Color32::from_rgb(0xbb, 0xbb, 0xbb),
];
const MEDIUM: [Color32; 6] = [
    Color32::from_rgb(0x66, 0x99, 0xcc),
    Color32::from_rgb(0x00, 0x44, 0x88),
    Color32::from_rgb(0xee, 0xcc, 0x66),
    Color32::from_rgb(0x99, 0x44, 0x55),
    Color32::from_rgb(0x99, 0x77, 0x00),
    Color32::from_rgb(0xee, 0x99, 0xaa),
];

#[derive(Debug, Copy, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChartPalette {
    #[default]
    Default,
    Bright,
    MediumContrast,
}
thread_local! {static PALETTE:Cell<ChartPalette>=const{Cell::new(ChartPalette::Default)};}

impl ChartPalette {
    pub fn apply(self) {
        PALETTE.set(self);
    }
    pub fn active() -> Self {
        PALETTE.get()
    }
    pub fn colors(self) -> Option<&'static [Color32]> {
        match self {
            Self::Default => None,
            Self::Bright => Some(&BRIGHT),
            Self::MediumContrast => Some(&MEDIUM),
        }
    }

    pub(super) fn pick(index: usize, avoid: &[Color32]) -> Option<Color32> {
        let colors = Self::active().colors()?;
        Some(
            (0..colors.len())
                .map(|offset| colors[(index % colors.len() + offset) % colors.len()])
                .find(|c| !avoid.contains(c))
                .unwrap_or(colors[index % colors.len()]),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{AppSettings, RingColor};
    use crate::theme::*;
    #[test]
    fn chart_palettes_recolor_all_branches_and_match_the_legend() {
        let orig = crate::views::theme_bits();
        let inputs = [
            ("x", true),
            ("x", true),
            ("x", true),
            ("a.mov", false),
            ("b.mov", false),
            ("c.mov", false),
            ("d.mov", false),
            ("e.mov", false),
        ];
        let mut keys = vec![orig];
        for scheme in [ChartPalette::Bright, ChartPalette::MediumContrast] {
            let data = serde_json::to_vec(&AppSettings {
                chart_palette: scheme,
                ..Default::default()
            })
            .unwrap();
            let saved: AppSettings = serde_json::from_slice(&data).unwrap();
            saved.chart_palette.apply();
            let key = crate::views::theme_bits();
            assert!(!keys.contains(&key));
            keys.push(key);
            let colors = scheme.colors().unwrap();
            let ring = sibling_palette(&inputs);
            for (n, &color) in ring.iter().enumerate() {
                assert!(colors.contains(&color));
                assert_ne!(color, ring[(n + 1) % ring.len()]);
                let child = color_child_of(color, n, &[color, ring[(n + 1) % ring.len()]]);
                assert!(colors.contains(&child));
                assert_ne!(child, color);
            }
            assert!(colors.contains(&color_for("x", true)));
            let legend = legend_for_names(inputs.into_iter());
            assert_eq!(legend, [("mov".to_owned(), color_for("a.MOV", false))]);
            assert!(colors.contains(&legend[0].1));
            for (i, (color, _)) in RingColor::age_legend().iter().enumerate() {
                assert_eq!(*color, colors[i]);
            }
        }
        ChartPalette::Default.apply();
        assert_eq!(crate::views::theme_bits(), orig);
    }
}
