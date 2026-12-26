//! The days of a month, to go to one of them or to pick one.

use super::job;
use crate::date;
use crate::theme::{self, Palette};
use chrono::{Datelike, Days, Months, NaiveDate};
use eframe::egui::{
    self, Align, Align2, CursorIcon, Event, Id, Label, Layout, Rect, Response, Sense, Ui, pos2,
    vec2,
};
use egui_phosphor::regular as icon;

/// Height of a week.
const WEEK: f32 = 27.0;
/// How far the wheel turns to get to another month.
const TURN: f32 = 40.0;

/// What there is on a day.
#[derive(Clone, Copy, Default)]
pub struct Marks {
    pub note: bool,
    pub tasks: bool,
}

pub struct Month<'a> {
    pub palette: &'a Palette,
    pub today: NaiveDate,
    /// The day that is open or was picked.
    pub chosen: Option<NaiveDate>,
}

/// A day and the field it has in the calendar.
pub struct Field {
    pub day: NaiveDate,
    pub response: Response,
}

/// The first day of the month that a day is in.
pub fn first(day: NaiveDate) -> NaiveDate {
    day.with_day(1).unwrap_or(day)
}

/// The same day of another month, or its last one if it is shorter.
pub fn step(day: NaiveDate, months: i32) -> NaiveDate {
    let by = Months::new(months.unsigned_abs());
    let to = if months < 0 { day.checked_sub_months(by) } else { day.checked_add_months(by) };
    to.unwrap_or(day)
}

impl Month<'_> {
    /// Draws the month that starts at `shown`. Returns the day under the pointer.
    pub fn show(
        &self,
        ui: &mut Ui,
        shown: &mut NaiveDate,
        marks: impl Fn(NaiveDate) -> Marks,
    ) -> Option<Field> {
        let p = self.palette;
        let area = Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), WEEK * 8.0));
        self.wheel(ui, area, shown);
        ui.allocate_ui_with_layout(
            vec2(area.width(), WEEK),
            Layout::right_to_left(Align::Center),
            |ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                for (glyph, tip, by) in
                    [(icon::CARET_RIGHT, "Next month", 1), (icon::CARET_LEFT, "Previous month", -1)]
                {
                    let (rect, r) = ui.allocate_exact_size(vec2(26.0, 24.0), Sense::click());
                    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tip));
                    let color = if r.hovered() { p.text } else { p.faint };
                    let font = theme::icons(13.0);
                    ui.painter().text(rect.center(), Align2::CENTER_CENTER, glyph, font, color);
                    if r.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                        *shown = step(*shown, by);
                    }
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.add_space(7.0);
                    let mut name = job(date::month(shown.month()), 13.0, 600.0, p.text);
                    let year = format!(" {}", shown.year());
                    let mut grey = theme::text(13.0, 450.0, false, p.faint);
                    grey.line_height = None;
                    name.append(&year, 0.0, grey);
                    let away = *shown != first(self.today);
                    let sense = if away { Sense::click() } else { Sense::hover() };
                    let r = ui.add(Label::new(name).selectable(false).sense(sense));
                    if away
                        && r.on_hover_text("Back to today")
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .clicked()
                    {
                        *shown = first(self.today);
                    }
                });
            },
        );

        let sunday = date::sunday_first();
        let width = (area.width() / 7.0).floor();
        let (row, _) = ui.allocate_exact_size(vec2(area.width(), WEEK * 0.75), Sense::hover());
        let centre = |rect: Rect, i: u32| rect.left() + width * (i as f32 + 0.5);
        for (i, name) in date::weekdays(sunday).into_iter().enumerate() {
            let at = pos2(centre(row, i as u32), row.center().y);
            let font = egui::FontId::proportional(10.5);
            ui.painter().text(at, Align2::CENTER_CENTER, name, font, p.faint);
        }
        let weekday = shown.weekday();
        let before =
            if sunday { weekday.num_days_from_sunday() } else { weekday.num_days_from_monday() };
        let start = *shown - Days::new(before.into());
        let mut found = None;
        let id = ui.scope_id().with("day");
        for week in 0..6 {
            let (row, _) = ui.allocate_exact_size(vec2(area.width(), WEEK), Sense::hover());
            for i in 0..7 {
                let day = start + Days::new(week * 7 + u64::from(i));
                let at = pos2(centre(row, i), row.center().y);
                let field = Rect::from_center_size(at, vec2(width, WEEK));
                if let Some(response) = self.day(ui, id, day, field, *shown, marks(day)) {
                    found = Some(Field { day, response });
                }
            }
        }
        found
    }

    /// Goes to other months with the wheel.
    fn wheel(&self, ui: &Ui, area: Rect, shown: &mut NaiveDate) {
        if !ui.rect_contains_pointer(area) {
            return;
        }
        let id = ui.scope_id().with("wheel");
        let mut turned: f32 = ui.data(|d| d.get_temp(id)).unwrap_or(0.0);
        ui.input(|i| {
            for e in &i.events {
                if let Event::MouseWheel { unit, delta, .. } = e {
                    turned += match unit {
                        egui::MouseWheelUnit::Point => delta.y,
                        _ => delta.y * TURN,
                    };
                }
            }
        });
        while turned.abs() >= TURN {
            *shown = step(*shown, if turned > 0.0 { -1 } else { 1 });
            turned -= TURN.copysign(turned);
        }
        ui.data_mut(|d| d.insert_temp::<f32>(id, turned));
    }

    fn day(
        &self,
        ui: &Ui,
        id: Id,
        day: NaiveDate,
        field: Rect,
        month: NaiveDate,
        marks: Marks,
    ) -> Option<Response> {
        let p = self.palette;
        let r = ui.interact(field, id.with(day), Sense::click());
        let r = r.on_hover_cursor(CursorIcon::PointingHand);
        let on = self.chosen == Some(day);
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, date::long(day)));
        let painter = ui.painter();
        let middle = field.center();
        if on || r.hovered() {
            let fill = if on { p.accent_soft } else { p.hover };
            painter.circle_filled(middle, WEEK / 2.0 - 0.5, fill);
        }
        let inside = first(day) == month;
        let (weight, color) = match () {
            _ if day == self.today => (750.0, p.accent),
            _ if !inside => (400.0, p.faint.gamma_multiply(0.55)),
            _ if marks.note || on => (550.0, p.text),
            _ => (400.0, p.muted),
        };
        let number = job(&day.day().to_string(), 12.0, weight, color);
        let number = ui.fonts_mut(|f| f.layout_job(number));
        // Numbers move up a little to make room for the dots.
        let up = if marks.note || marks.tasks { 2.0 } else { 0.0 };
        let at = middle - number.size() / 2.0 - vec2(0.0, up);
        painter.galley(at.round(), number, color);
        let dots = [(marks.note, p.faint), (marks.tasks, p.accent)];
        let dots: Vec<_> = dots.iter().filter(|d| d.0).collect();
        for (i, (_, color)) in dots.iter().enumerate() {
            let x = middle.x + (i as f32 - (dots.len() - 1) as f32 / 2.0) * 5.0;
            let color = if inside { *color } else { color.gamma_multiply(0.5) };
            painter.circle_filled(pos2(x, middle.y + 8.0), 1.5, color);
        }
        (r.hovered() || r.clicked() || r.middle_clicked()).then_some(r)
    }
}
