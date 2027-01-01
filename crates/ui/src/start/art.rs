//! Ilustração vetorial do cartão. A animação termina depois da abertura
//! e das interações. Nenhum elemento clicável muda de posição.

use std::f32::consts::{FRAC_PI_2, PI};

use egui::{Color32, Mesh, Pos2, Rect, Shape, Stroke, Ui, Vec2, pos2, vec2};

use crate::motion;
use crate::theme::rgb;

pub(super) const BASE: Color32 = rgb(0x1936A2);

/// O primeiro plano fica escuro sob os números. As linhas da rede
/// começam onde termina o texto e atravessam as duas janelas.
pub(super) fn banner(ui: &Ui, rect: Rect, wide: bool, active: bool, copied: bool) -> Shape {
    let mut art = Vec::with_capacity(44);
    let id = ui.make_persistent_id("cartão local");
    let enter = motion::entrance(ui, id, 0.68);
    let over = ui.rect_contains_pointer(rect);
    let hover = ui.ctx().animate_bool_with_time_and_easing(
        id.with("ponteiro"),
        over,
        motion::seconds(ui, 0.30),
        egui::emath::easing::cubic_out,
    );
    let pulse =
        ui.ctx()
            .animate_bool_with_time(id.with("cópia"), copied, motion::seconds(ui, 0.26));
    let mut mesh = Mesh::default();
    let tint = |a: Color32| {
        if active {
            a
        } else {
            a.lerp_to_gamma(rgb(0x253449), 0.77)
        }
    };
    // Faixas verticais seguem exatamente o arredondamento do cartão.
    let r = 18.;
    for i in 0..=128 {
        let t = i as f32 / 128.;
        let x = (1. - (t * PI).cos()) * 0.5;
        let d = (r - x.min(1. - x) * rect.width()).max(0.);
        let dy = r - (r * r - d * d).max(0.).sqrt();
        let glow = ((x - 0.72) * PI).cos().max(0.).powi(2);
        let top = rgb(0x102E97).lerp_to_gamma(rgb(0x385AFF), x);
        let base = rgb(0x2045C7).lerp_to_gamma(rgb(0x5B36DD), x);
        let x = rect.left() + rect.width() * x;
        mesh.colored_vertex(
            pos2(x, rect.top() + dy),
            tint(top.lerp_to_gamma(rgb(0x008DE8), glow * 0.75)),
        );
        mesh.colored_vertex(
            pos2(x, rect.bottom() - dy),
            tint(base.lerp_to_gamma(rgb(0x426DFF), glow * 0.25)),
        );
        if i > 0 {
            let k = i * 2;
            mesh.add_triangle(k - 2, k - 1, k);
            mesh.add_triangle(k, k - 1, k + 1);
        }
    }
    art.push(Shape::mesh(mesh));
    let drift = 1. - enter;
    let span = rect.width() * if wide { 0.46 } else { 0.33 };
    // A opacidade de cada fio cresce para a direita, longe dos controles.
    let mut threads = Mesh::default();
    for i in 0..22 {
        let f = i as f32 / 21.;
        for j in 0..=50 {
            let t = j as f32 / 50.;
            let phase = t * 5.2 - f * 1.9 + 0.22 * hover + drift * 1.5;
            let y = 0.50 + (0.22 * f - 0.11) + 0.23 * phase.sin();
            let x = rect.right() - span * (1. - t);
            let y = rect.top() + y * rect.height();
            let alpha = if wide { 54. } else { 18. };
            let light = Color32::from_white_alpha((alpha * enter * (t * 3.).min(1.)) as u8);
            threads.colored_vertex(pos2(x, y - 0.85), Color32::TRANSPARENT);
            threads.colored_vertex(pos2(x, y), light);
            threads.colored_vertex(pos2(x, y + 0.85), Color32::TRANSPARENT);
            if j > 0 {
                for k in [0, 1] {
                    let left = (i * 51 + j - 1) * 3 + k;
                    threads.add_triangle(left, left + 1, left + 3);
                    threads.add_triangle(left + 3, left + 1, left + 4);
                }
            }
        }
    }
    art.push(Shape::mesh(threads));
    if wide {
        let origin = rect.right_center() - vec2(117., 0.);
        let scale = ((rect.width() - 380.) / 235.).clamp(0.72, 1.);
        let at = |x, y| origin + vec2(x, y) * scale;
        let lift = drift * 18. + hover * 3.;
        window(&mut art, at(-27. - lift, -14. + lift), scale, false);
        window(&mut art, at(20. + lift * 0.6, 11. - lift), scale, true);
        let tip = at(
            28. + drift * 28. - 5. * hover,
            6. + drift * 14. - hover * 4.,
        );
        cursor(&mut art, tip, scale * (1. - pulse * 0.08));
        if pulse > 0. && pulse < 1. && copied {
            art.push(Shape::circle_stroke(
                tip,
                32. * pulse,
                Stroke::new(2., Color32::from_white_alpha(((1. - pulse) * 240.) as u8)),
            ));
        }
    }
    Shape::Vec(art)
}

fn cursor(art: &mut Vec<Shape>, tip: Pos2, scale: f32) {
    // A seta tem reentrâncias nas duas laterais da haste.
    let outline = [
        vec2(0., 0.),
        vec2(9., 36.),
        vec2(15., 25.),
        vec2(24., 37.),
        vec2(31., 32.),
        vec2(22., 20.),
        vec2(35., 17.),
    ];
    for (shift, color) in [
        (vec2(1., 3.), Color32::from_black_alpha(52)),
        (Vec2::ZERO, Color32::WHITE),
    ] {
        let points = outline.map(|p| tip + shift + p * scale);
        let mut mesh = Mesh::default();
        for point in points {
            mesh.colored_vertex(point, color);
        }
        for [a, b, c] in [[0, 1, 2], [0, 2, 5], [0, 5, 6], [2, 3, 4], [2, 4, 5]] {
            mesh.add_triangle(a, b, c);
        }
        art.push(Shape::mesh(mesh));
        if color == Color32::WHITE {
            art.push(Shape::closed_line(
                points.to_vec(),
                Stroke::new(1.7, rgb(0x2148B1)),
            ));
        }
    }
}

fn window(art: &mut Vec<Shape>, center: Pos2, scale: f32, front: bool) {
    let at = |x: f32, y: f32| center + vec2(x, y - 0.14 * x) * scale;
    let corners = [(44., -26.), (44., 26.), (-44., 26.), (-44., -26.)];
    let edge: Vec<Pos2> = corners
        .iter()
        .enumerate()
        .flat_map(|(i, &(x, y))| {
            (0..=6).map(move |step| {
                let angle = (i as f32 - 1. + step as f32 / 6.) * FRAC_PI_2;
                at(x + 9. * angle.cos(), y + 9. * angle.sin())
            })
        })
        .collect();
    let (a, b) = if front {
        (rgb(0x68C6FF), rgb(0x2451DD))
    } else {
        (rgb(0xB7A9FF), rgb(0x4336CC))
    };
    let mut surface = Mesh::default();
    surface.colored_vertex(center, a.lerp_to_gamma(b, 0.5).gamma_multiply(0.92));
    for (i, &pos) in edge.iter().enumerate() {
        let t = (0.5 + (pos.y - center.y) * 0.011 + (pos.x - center.x) * 0.004).clamp(0., 1.);
        surface.colored_vertex(pos, a.lerp_to_gamma(b, t).gamma_multiply(0.92));
        surface.add_triangle(0, i as u32 + 1, ((i + 1) % edge.len()) as u32 + 1);
    }
    art.push(Shape::mesh(surface));
    art.push(Shape::closed_line(
        edge,
        Stroke::new(1.4, Color32::from_white_alpha(185)),
    ));
    art.push(Shape::line_segment(
        [at(-52., -19.), at(52., -19.)],
        Stroke::new(1., Color32::from_white_alpha(84)),
    ));
    for x in [-43., -36., -29.] {
        art.push(Shape::circle_filled(
            at(x, -27.),
            1.8 * scale,
            Color32::from_white_alpha(225),
        ));
    }
}
