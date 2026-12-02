//! The owner's original NanoDoc logo, without recoloring or reconstructing its paths.

pub(crate) fn image(size: f32) -> egui::Image<'static> {
    egui::Image::new(egui::include_image!("../../../assets/app-icon/nanopdf.svg")).fit_to_exact_size(egui::Vec2::splat(size)).alt_text("NanoDoc logo")
}
