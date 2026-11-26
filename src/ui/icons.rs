//! Small line icons drawn with egui's painter, so they stay sharp at any
//! size and take the colour of the text around them. Each is drawn on a
//! 24 × 24 grid scaled to the rectangle given.
use eframe::egui::{self, Color32, Pos2, Rect, Stroke};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Icon {
    Home,
    Chat,
    Calendar,
    Tools,
    Mail,
    Folder,
    Computer,
    Link,
    Person,
    People,
    Gear,
    Order,
    Council,
    Hall,
    Rings,
    Letter,
    Plan,
    Megaphone,
    Search,
    Shield,
    Arrow,
}

pub fn draw(painter: &egui::Painter, rect: Rect, icon: Icon, colour: Color32) {
    let scale = rect.width().min(rect.height()) / 24.0;
    let origin = rect.center() - egui::vec2(12.0, 12.0) * scale;
    let at = |x: f32, y: f32| -> Pos2 { origin + egui::vec2(x, y) * scale };
    let stroke = Stroke::new((1.7 * scale).max(1.2), colour);
    let line = |points: &[(f32, f32)]| {
        painter.add(egui::Shape::line(points.iter().map(|&(x, y)| at(x, y)).collect(), stroke));
    };
    let closed = |points: &[(f32, f32)]| {
        painter.add(egui::Shape::closed_line(points.iter().map(|&(x, y)| at(x, y)).collect(), stroke));
    };
    let circle = |x: f32, y: f32, r: f32| {
        painter.circle_stroke(at(x, y), r * scale, stroke);
    };
    let dot = |x: f32, y: f32, r: f32| {
        painter.circle_filled(at(x, y), r * scale, colour);
    };
    let frame = |x0: f32, y0: f32, x1: f32, y1: f32, r: f32| {
        painter.rect_stroke(Rect::from_min_max(at(x0, y0), at(x1, y1)), r * scale, stroke);
    };
    match icon {
        Icon::Home => {
            line(&[(3.0, 11.0), (12.0, 4.0), (21.0, 11.0)]);
            line(&[(5.5, 9.5), (5.5, 20.0), (18.5, 20.0), (18.5, 9.5)]);
            line(&[(10.0, 20.0), (10.0, 14.5), (14.0, 14.5), (14.0, 20.0)]);
        }
        Icon::Chat => {
            closed(&[(4.0, 5.0), (20.0, 5.0), (20.0, 16.0), (10.0, 16.0), (5.5, 20.0), (5.5, 16.0), (4.0, 16.0)]);
            dot(8.5, 10.5, 1.1);
            dot(12.0, 10.5, 1.1);
            dot(15.5, 10.5, 1.1);
        }
        Icon::Calendar => {
            frame(4.0, 5.5, 20.0, 20.0, 2.5);
            line(&[(4.0, 10.0), (20.0, 10.0)]);
            line(&[(8.5, 3.5), (8.5, 7.0)]);
            line(&[(15.5, 3.5), (15.5, 7.0)]);
            dot(9.0, 14.5, 1.1);
            dot(12.0, 14.5, 1.1);
            dot(15.0, 14.5, 1.1);
        }
        Icon::Tools => {
            frame(4.0, 4.0, 10.5, 10.5, 2.0);
            frame(13.5, 4.0, 20.0, 10.5, 2.0);
            frame(4.0, 13.5, 10.5, 20.0, 2.0);
            frame(13.5, 13.5, 20.0, 20.0, 2.0);
        }
        Icon::Mail | Icon::Letter => {
            frame(3.5, 6.0, 20.5, 18.5, 2.0);
            line(&[(4.0, 7.0), (12.0, 13.0), (20.0, 7.0)]);
        }
        Icon::Folder => {
            closed(&[(3.5, 6.0), (9.5, 6.0), (11.5, 8.0), (20.5, 8.0), (20.5, 19.0), (3.5, 19.0)]);
        }
        Icon::Computer => {
            frame(3.5, 4.5, 20.5, 15.5, 2.0);
            line(&[(9.0, 20.0), (15.0, 20.0)]);
            line(&[(12.0, 15.5), (12.0, 20.0)]);
        }
        Icon::Link => {
            frame(3.0, 9.0, 12.0, 15.0, 3.0);
            frame(12.0, 9.0, 21.0, 15.0, 3.0);
        }
        Icon::Person => {
            circle(12.0, 8.0, 3.8);
            line(&[(4.5, 20.0), (5.5, 16.5), (8.5, 14.0), (15.5, 14.0), (18.5, 16.5), (19.5, 20.0)]);
        }
        Icon::People | Icon::Council => {
            circle(9.0, 8.5, 3.2);
            line(&[(2.5, 19.5), (3.5, 16.0), (6.5, 14.0), (11.5, 14.0), (14.5, 16.0), (15.5, 19.5)]);
            circle(16.5, 8.0, 2.6);
            line(&[(16.0, 13.0), (19.0, 13.5), (21.0, 16.0), (21.5, 18.5)]);
        }
        Icon::Gear => {
            circle(12.0, 12.0, 3.0);
            for i in 0..8 {
                let angle = i as f32 * std::f32::consts::FRAC_PI_4;
                let (s, c) = angle.sin_cos();
                line(&[(12.0 + 5.5 * c, 12.0 + 5.5 * s), (12.0 + 8.0 * c, 12.0 + 8.0 * s)]);
            }
            circle(12.0, 12.0, 5.5);
        }
        Icon::Order => {
            closed(&[(6.0, 3.5), (14.5, 3.5), (18.5, 7.5), (18.5, 20.5), (6.0, 20.5)]);
            line(&[(14.5, 3.5), (14.5, 7.5), (18.5, 7.5)]);
            line(&[(9.0, 11.5), (15.5, 11.5)]);
            line(&[(9.0, 14.5), (15.5, 14.5)]);
            line(&[(9.0, 17.5), (12.5, 17.5)]);
        }
        Icon::Hall => {
            line(&[(3.0, 9.0), (12.0, 4.0), (21.0, 9.0)]);
            line(&[(3.0, 20.0), (21.0, 20.0)]);
            for x in [6.0, 10.0, 14.0, 18.0] {
                line(&[(x, 10.5), (x, 17.5)]);
            }
        }
        Icon::Rings => {
            circle(9.0, 14.0, 5.0);
            circle(15.0, 14.0, 5.0);
            line(&[(13.5, 5.5), (15.0, 3.5), (16.5, 5.5)]);
        }
        Icon::Plan => {
            closed(&[(3.5, 6.0), (9.0, 4.0), (15.0, 6.0), (20.5, 4.0), (20.5, 18.0), (15.0, 20.0), (9.0, 18.0), (3.5, 20.0)]);
            line(&[(9.0, 4.0), (9.0, 18.0)]);
            line(&[(15.0, 6.0), (15.0, 20.0)]);
        }
        Icon::Megaphone => {
            closed(&[(4.0, 10.0), (8.0, 10.0), (16.0, 5.5), (16.0, 18.5), (8.0, 14.0), (4.0, 14.0)]);
            line(&[(8.0, 14.0), (9.5, 19.5)]);
            line(&[(18.5, 9.5), (19.5, 12.0), (18.5, 14.5)]);
        }
        Icon::Search => {
            circle(10.5, 10.5, 6.0);
            line(&[(15.0, 15.0), (20.0, 20.0)]);
        }
        Icon::Shield => {
            closed(&[(12.0, 3.5), (19.5, 6.0), (19.5, 11.5), (17.5, 16.5), (12.0, 20.5), (6.5, 16.5), (4.5, 11.5), (4.5, 6.0)]);
            line(&[(8.5, 12.0), (11.0, 14.5), (15.5, 9.5)]);
        }
        Icon::Arrow => {
            line(&[(4.0, 12.0), (19.0, 12.0)]);
            line(&[(13.5, 6.5), (19.0, 12.0), (13.5, 17.5)]);
        }
    }
}

/// An icon in a rounded tile of a soft colour, as on the tool cards.
pub fn tile(painter: &egui::Painter, rect: Rect, icon: Icon, fill: Color32, ink: Color32) {
    painter.rect_filled(rect, rect.width() * 0.28, fill);
    draw(painter, rect.shrink(rect.width() * 0.24), icon, ink);
}
