use super::*;
use egui::Color32;

#[test]
fn png_round_trips_size_and_pixels() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("shot.png");
    let mut image = egui::ColorImage::filled([3, 2], Color32::from_rgb(1, 2, 3));
    image.pixels_mut()[4] = Color32::from_rgb(200, 100, 50);
    save_png(&path, &image).unwrap();

    let decoder = png::Decoder::new(std::io::BufReader::new(File::open(&path).unwrap()));
    let mut reader = decoder.read_info().unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    assert_eq!((info.width, info.height), (3, 2));
    assert_eq!(&buf[0..4], &[1, 2, 3, 255]);
    assert_eq!(&buf[16..20], &[200, 100, 50, 255]);
}
