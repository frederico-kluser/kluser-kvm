//! Pictogramas do aplicativo em uma malha de 24 pontos.
use egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, vec2};

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Icon {
    Options,
    Copy,
    Check,
    Pause,
    Arrow,
    Monitor,
    Cursor,
    Shield,
    Keyboard,
    Eye,
}

impl Icon {
    pub(crate) fn paint(self, p: &Painter, center: Pos2, side: f32, color: Color32) {
        let scale = side / 24.;
        let at = |x: f32, y: f32| center + vec2(x - 12., y - 12.) * scale;
        let stroke = Stroke::new(1.9 * scale, color);
        let path = |points: &[(f32, f32)]| {
            p.add(Shape::line(
                points.iter().map(|&(x, y)| at(x, y)).collect(),
                stroke,
            ));
        };
        let rect = |x, y, w, h| {
            p.rect_stroke(
                Rect::from_min_size(at(x, y), vec2(w, h) * scale),
                2,
                stroke,
                StrokeKind::Middle,
            );
        };
        match self {
            Self::Options => {
                for (x, y) in [(8., 5.), (16., 12.), (10., 19.)] {
                    path(&[(2., y), (x - 2.5, y)]);
                    path(&[(x + 2.5, y), (22., y)]);
                    p.circle_stroke(at(x, y), 2.6 * scale, stroke);
                }
            }
            Self::Copy => {
                rect(8., 8., 13., 13.);
                path(&[
                    (5., 16.),
                    (4., 16.),
                    (3., 15.),
                    (3., 4.),
                    (4., 3.),
                    (15., 3.),
                    (16., 4.),
                    (16., 5.),
                ]);
            }
            Self::Check => path(&[(3., 12.), (9., 18.), (21., 5.5)]),
            Self::Pause => {
                for x in [8., 16.] {
                    p.rect_filled(
                        Rect::from_center_size(at(x, 12.), vec2(4., 16.) * scale),
                        1,
                        color,
                    );
                }
            }
            Self::Arrow => {
                path(&[(3., 12.), (21., 12.)]);
                path(&[(13., 4.), (21., 12.), (13., 20.)]);
            }
            Self::Monitor => {
                rect(2., 3.5, 20., 14.);
                path(&[(12., 17.5), (12., 21.)]);
                path(&[(8., 21.), (16., 21.)]);
            }
            Self::Cursor => path(&[(4., 3.), (21., 10.), (14., 13.), (11., 21.), (4., 3.)]),
            Self::Shield => {
                path(&[
                    (12., 2.),
                    (20., 5.),
                    (20., 11.),
                    (19., 15.),
                    (16., 19.),
                    (12., 22.),
                    (8., 19.),
                    (5., 15.),
                    (4., 11.),
                    (4., 5.),
                    (12., 2.),
                ]);
                path(&[(8.5, 11.), (11., 13.5), (15.5, 9.)]);
            }
            Self::Keyboard => {
                rect(1., 5., 22., 14.);
                for x in [5., 8.5, 12., 15.5, 19.] {
                    for y in [9., 12.] {
                        p.circle_filled(at(x, y), scale, color);
                    }
                }
                path(&[(7., 15.5), (17., 15.5)]);
            }
            Self::Eye => {
                for sign in [-1., 1.] {
                    p.add(Shape::line(
                        (0..=20)
                            .map(|i| {
                                let u = i as f32 / 20.;
                                at(
                                    1. + 22. * u,
                                    12. + sign * 7. * (std::f32::consts::PI * u).sin(),
                                )
                            })
                            .collect(),
                        stroke,
                    ));
                }
                p.circle_stroke(center, 3. * scale, stroke);
            }
        }
    }
}
