//! The alarm history of the selected camera, shown in the sidebar.
#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::time::{Duration, Instant};

use chrono::NaiveDate;
use egui::{
    Align2, ColorImage, Context, CursorIcon, FontId, Id, Image, Modal, ProgressBar, Rect, Role,
    ScrollArea, Sense, Stroke, StrokeKind, TextureHandle, TextureOptions, Ui, Vec2, WidgetInfo,
    pos2, vec2,
};

use super::theme;
use crate::state::{Alarm, AppState, CLIP_SECONDS, ClipStatus, Intent, Picture};

pub const LOADING: &str = "Memuat alarm...";
pub const EMPTY: &str = "Belum ada alarm.";
pub const FAILED: &str = "Gagal memuat alarm.";
pub const LOADING_PICTURE: &str = "Memuat gambar...";
pub const NO_PICTURE: &str = "Gambar tidak tersedia.";
pub const PICTURE: &str = "Gambar alarm";
pub const PREVIEW: &str = "Perbesar gambar";
pub const CLOSE: &str = "Tutup";
pub const DOWNLOAD: &str = "Unduh";
pub const PLAY: &str = "Putar";
pub const NEEDS_DOWNLOAD: &str = "Unduh dulu untuk memutar (30 detik rekaman).";
pub const DOWNLOADING: &str = "Mengunduh rekaman...";
pub const DOWNLOADED: &str = "Rekaman sudah diunduh.";
pub const INCOMPLETE: &str = "Rekaman belum utuh. Bisa diputar, atau unduh lagi.";
pub const DOWNLOAD_FAILED: &str = "Unduhan gagal. Lihat log.";

const CARD_PADDING: f32 = 6.0;
/// Room for the line under the picture.
const TEXT_HEIGHT: f32 = 24.0;
pub const TODAY: &str = "HARI INI";
pub const YESTERDAY: &str = "KEMARIN";
pub const BADGE_READY: &str = "Diunduh";
pub const BADGE_DOWNLOADING: &str = "Mengunduh...";
pub const BADGE_FAILED: &str = "Gagal";

/// Textures of the pictures shown, so each is uploaded once.
#[derive(Default)]
pub struct History {
    textures: HashMap<String, (Picture, TextureHandle)>,
    /// The enlarged picture, uploaded while the preview is open.
    preview: Option<Preview>,
}

struct Preview {
    /// Alarm id.
    id: String,
    /// `None` until the picture has arrived.
    texture: Option<TextureHandle>,
}

impl History {
    pub fn show(&mut self, ui: &mut Ui, state: &AppState) {
        let Some(watch) = &state.watch else {
            return;
        };
        self.textures
            .retain(|id, _| watch.pictures.contains_key(id));
        if watch.failed {
            ui.colored_label(theme::ERROR, FAILED);
        } else if watch.waiting {
            ui.label(LOADING);
        } else if watch.alarms.is_empty() {
            ui.label(EMPTY);
        }
        ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                let today = chrono::Local::now().date_naive();
                let mut day = "";
                for alarm in &watch.alarms {
                    let (date, time) = alarm.time.split_once(' ').unwrap_or(("", &alarm.time));
                    if date != day {
                        day = date;
                        ui.add_space(4.0);
                        ui.label(theme::section_label(&day_label(date, today)));
                    }
                    self.card(ui, alarm, time, watch.pictures.get(&alarm.id), state);
                }
            });
    }

    /// One alarm: picture, time and the state of its recording. The whole card
    /// opens the preview.
    fn card(
        &mut self,
        ui: &mut Ui,
        alarm: &Alarm,
        time: &str,
        picture: Option<&Option<Picture>>,
        state: &AppState,
    ) {
        // The scroll bar floats over the content; keep the card clear of it.
        let scroll = ui.spacing().scroll;
        let width = ui.available_width() - scroll.bar_width - scroll.bar_inner_margin;
        let inner = width - 2.0 * CARD_PADDING;
        // Cameras send 16:9; the box is there before the picture arrives.
        let thumb_height = (inner * 9.0 / 16.0).round();
        let size = vec2(width, thumb_height + TEXT_HEIGHT + 2.0 * CARD_PADDING);
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        let response = response.on_hover_cursor(CursorIcon::PointingHand);
        response.widget_info(|| {
            WidgetInfo::labeled(Role::Button, true, format!("{PREVIEW} {}", alarm.time))
        });
        if response.clicked() {
            self.preview = Some(Preview {
                id: alarm.id.clone(),
                texture: None,
            });
        }
        if !ui.is_rect_visible(rect) {
            return;
        }
        let radius = f32::from(theme::CONTROL_RADIUS);
        let border = if response.hovered() {
            theme::ACCENT
        } else {
            theme::BORDER
        };
        ui.painter().rect(
            rect,
            radius,
            theme::BUTTON_FILL,
            Stroke::new(1.0, border),
            StrokeKind::Inside,
        );

        let thumb = Rect::from_min_size(
            rect.min + Vec2::splat(CARD_PADDING),
            vec2(inner, thumb_height),
        );
        if let Some(Some(picture)) = picture {
            let texture = self.texture(ui, &alarm.id, picture);
            Image::new((texture.id(), thumb.size()))
                .corner_radius(theme::CONTROL_RADIUS)
                .paint_at(ui, thumb);
        } else {
            ui.painter().rect_filled(thumb, radius, theme::INPUT_FILL);
            ui.painter().text(
                thumb.center(),
                Align2::CENTER_CENTER,
                placeholder(alarm, picture),
                FontId::proportional(11.0),
                theme::MUTED,
            );
        }

        let line = thumb.bottom() + CARD_PADDING + TEXT_HEIGHT / 2.0 - 3.0;
        ui.painter().text(
            pos2(thumb.left(), line),
            Align2::LEFT_CENTER,
            time,
            FontId::proportional(14.0),
            theme::TEXT,
        );
        let downloading = state.download.as_ref().is_some_and(|d| d.id == alarm.id);
        let badge = match state.clips.get(&alarm.id) {
            _ if downloading => Some((BADGE_DOWNLOADING, theme::ACCENT)),
            Some(ClipStatus::Ready(_)) => Some((BADGE_READY, theme::ONLINE)),
            Some(ClipStatus::Failed) => Some((BADGE_FAILED, theme::ERROR)),
            None => None,
        };
        if let Some((text, color)) = badge {
            ui.painter().text(
                pos2(thumb.right(), line),
                Align2::RIGHT_CENTER,
                text,
                FontId::proportional(11.0),
                color,
            );
        }
    }

    /// The enlarged picture over the whole window. Closed by the button, Esc,
    /// a click outside, or when its alarm is no longer listed.
    pub fn show_preview(
        &mut self,
        ctx: &Context,
        state: &AppState,
        now: Instant,
    ) -> Option<Intent> {
        let preview = self.preview.as_mut()?;
        let listed = state.watch.as_ref().and_then(|watch| {
            let alarm = watch.alarms.iter().find(|a| a.id == preview.id)?;
            Some((alarm, watch.pictures.get(&alarm.id)))
        });
        let Some((alarm, picture)) = listed else {
            self.preview = None;
            return None;
        };
        if preview.texture.is_none()
            && let Some(Some(picture)) = picture
        {
            preview.texture = Some(full_texture(ctx, picture));
        }
        let mut intent = None;
        let mut close = false;
        let modal = Modal::new(Id::unique("alarm_preview")).show(ctx, |ui| {
            if let Some(texture) = &preview.texture {
                let size = texture.resolution_vec2();
                // Fill most of the window, whatever the camera's resolution.
                let room = ctx.content_rect().size() * 0.85 - vec2(0.0, 70.0);
                let scale = (room.x / size.x).min(room.y / size.y);
                ui.add(Image::new((texture.id(), size * scale)).alt_text(PICTURE));
            } else {
                ui.label(placeholder(alarm, picture));
            }
            let clip = state.clips.get(&alarm.id);
            let download = state.download.as_ref().filter(|d| d.id == alarm.id);
            ui.label(match clip {
                _ if download.is_some() => DOWNLOADING,
                None => NEEDS_DOWNLOAD,
                Some(ClipStatus::Ready(file)) if file.complete => DOWNLOADED,
                Some(ClipStatus::Ready(_)) => INCOMPLETE,
                Some(ClipStatus::Failed) => DOWNLOAD_FAILED,
            });
            if let Some(download) = download {
                // The cloud reports no progress; a download takes about as
                // long as the footage, so the bar follows the time.
                let elapsed = now.saturating_duration_since(download.since).as_secs_f32();
                let done = (elapsed / f32::from(CLIP_SECONDS)).min(0.95);
                ui.add(
                    ProgressBar::new(done)
                        .fill(theme::ACCENT)
                        .corner_radius(theme::CONTROL_RADIUS),
                );
                // Beside the bar: no text color reads on both its halves.
                ui.label(format!("{:.0}%", done * 100.0));
                ctx.request_repaint_after(Duration::from_millis(200));
            }
            ui.horizontal(|ui| {
                ui.label(&alarm.time);
                let enabled = state.download_enabled(&alarm.id);
                let button = egui::Button::new(DOWNLOAD);
                if ui.add_enabled(enabled, button).clicked() {
                    intent = Some(Intent::DownloadClip(alarm.id.clone()));
                }
                let ready = matches!(clip, Some(ClipStatus::Ready(_)));
                if ui.add_enabled(ready, egui::Button::new(PLAY)).clicked() {
                    intent = Some(Intent::PlayClip(alarm.id.clone()));
                    close = true;
                }
                close |= ui.button(CLOSE).clicked();
            });
        });
        if close || modal.should_close() {
            self.preview = None;
        }
        intent
    }

    fn texture(&mut self, ui: &Ui, id: &str, picture: &Picture) -> &TextureHandle {
        let load = || {
            let image =
                ColorImage::from_rgba_unmultiplied([picture.width, picture.height], &picture.rgba);
            ui.ctx().load_texture(id, image, TextureOptions::LINEAR)
        };
        let entry = self
            .textures
            .entry(id.to_owned())
            .or_insert_with(|| (picture.clone(), load()));
        // Another camera can reuse an id.
        if entry.0 != *picture {
            *entry = (picture.clone(), load());
        }
        &entry.1
    }
}

/// What stands in for a picture that is not there (yet).
fn placeholder(alarm: &Alarm, picture: Option<&Option<Picture>>) -> &'static str {
    if alarm.picture.is_none() || picture.is_some() {
        NO_PICTURE
    } else {
        LOADING_PICTURE
    }
}

/// Heading of the alarms of one day.
fn day_label(date: &str, today: NaiveDate) -> String {
    let Ok(day) = NaiveDate::parse_from_str(date, "%Y-%m-%d") else {
        return date.to_owned();
    };
    match (today - day).num_days() {
        0 => TODAY.to_owned(),
        1 => YESTERDAY.to_owned(),
        _ => day.format("%d/%m/%Y").to_string(),
    }
}

/// The full picture, or the thumbnail when the file cannot be decoded.
fn full_texture(ctx: &Context, picture: &Picture) -> TextureHandle {
    let image = match image::load_from_memory(&picture.file) {
        Ok(full) => {
            let full = full.into_rgba8();
            let size = [full.width() as usize, full.height() as usize];
            ColorImage::from_rgba_unmultiplied(size, &full)
        }
        Err(_) => {
            ColorImage::from_rgba_unmultiplied([picture.width, picture.height], &picture.rgba)
        }
    };
    ctx.load_texture("alarm_preview", image, TextureOptions::LINEAR)
}
