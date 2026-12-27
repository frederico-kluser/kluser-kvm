//! A tela do outro computador, na janela de quem controla.
//!
//! A imagem chega como o decodificador a deixou, em planos de luz e de cor, e a placa de vídeo converte e
//! redimensiona. Cada desenho pega a mais nova, e aqui só fica a cópia que está na placa: quando não há mais o que
//! mostrar, ela é descartada no mesmo quadro.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use egui::epaint::PaintCallbackInfo;
use egui::{Context, Painter, Rect, Vec2, vec2};
use egui_wgpu::wgpu;
use egui_wgpu::{Callback, CallbackResources, CallbackTrait, RenderState, ScreenDescriptor};
use kkvm_engine::Snapshot;
use kkvm_media::{Colors, Layout, Picture, Plane, Screen};
use kkvm_platform::SessionKind;

/// Até aqui acima do tamanho original, a imagem fica nele: um pixel de lá para um daqui, sem borrar o texto.
const NEARLY: f32 = 1.05;
/// Encolher mais do que isto só acontece em uma miniatura, que não precisa de mais amostras.
const MOST_TAPS: u32 = 12;

/// Prepara a placa de vídeo de uma janela para mostrar a tela do outro computador. Sem isto, o lugar da imagem
/// fica vazio.
pub fn install_viewer(state: &RenderState) {
    let press = Press::new(&state.device, state.target_format);
    state.renderer.write().callback_resources.insert(press);
}

/// Onde uma imagem cabe inteira e sem deformar, no meio deste espaço. O resultado é em pixels da janela, com os
/// cantos em pixels inteiros.
fn fit(within: Rect, (width, height): (u32, u32), scale: f32) -> Rect {
    let room = (within * scale).round();
    let size = vec2(width as f32, height as f32);
    let most = (room.width() / size.x).min(room.height() / size.y);
    let ratio = match (1.0..NEARLY).contains(&most) {
        true => 1.0,
        false => most,
    };
    let size = (size * ratio).round().max(Vec2::splat(1.0));
    Rect::from_min_size((room.center() - size / 2.0).round(), size)
}

/// Quantos pixels da janela cabem em uma unidade do mouse deste computador. O Windows e o X11 contam o movimento
/// em pixels. O macOS e o Wayland, em pontos.
pub(crate) fn mouse_unit(ctx: &Context, view: &Snapshot) -> f32 {
    let session = view.abilities.as_ref().map(|a| a.session);
    let in_pixels = match session {
        Some(SessionKind::WindowsDesktop | SessionKind::X11) => true,
        Some(SessionKind::MacAqua | SessionKind::Wayland | SessionKind::None) => false,
        None => cfg!(target_os = "windows"),
    };
    match in_pixels {
        true => 1.0,
        false => ctx.native_pixels_per_point().unwrap_or(1.0),
    }
}

/// O que a janela mostra da tela do outro computador, entre um quadro e outro.
#[derive(Default)]
pub(crate) struct Viewer {
    shelf: Shelf,
    /// A imagem deste quadro da janela e o tamanho dela, em 1/256 da unidade do mouse.
    shown: Option<(Screen, [u32; 2])>,
    /// O que já foi dito ao motor.
    told: Option<(Screen, [u32; 2])>,
}

impl Viewer {
    /// Desenha a imagem no meio deste espaço, se já há uma. Devolve onde ela ficou.
    pub fn show(
        &mut self,
        painter: &Painter,
        screen: &Screen,
        within: Rect,
        mouse_unit: f32,
    ) -> Option<Rect> {
        let (_, picture) = screen.latest()?;
        let size = (picture.width, picture.height);
        let scale = painter.ctx().pixels_per_point();
        let at = fit(within, size, scale);
        let canvas = at.size() / mouse_unit * 256.0;
        let canvas = [canvas.x, canvas.y].map(|side| side.round() as u32);
        self.shown = Some((screen.clone(), canvas));
        let drawing = Drawing {
            shelf: Arc::clone(&self.shelf),
            screen: screen.clone(),
            size,
            at,
        };
        let place = at / scale;
        painter.add(Callback::new_paint_callback(place, drawing));
        Some(place)
    }

    /// Encerra um quadro da janela. Devolve o tamanho da imagem, se ele mudou: zero quando não há nenhuma.
    pub fn settle(&mut self) -> Option<[u32; 2]> {
        let shown = self.shown.take();
        if shown.is_none() {
            *lock(&self.shelf) = None;
        }
        if shown == self.told {
            return None;
        }
        let size = shown.as_ref().map_or([0, 0], |(_, size)| *size);
        self.told = shown;
        Some(size)
    }
}

/// A cópia que está na placa de vídeo, se há alguma.
type Shelf = Arc<Mutex<Option<Film>>>;

fn lock(shelf: &Shelf) -> MutexGuard<'_, Option<Film>> {
    shelf.lock().unwrap_or_else(PoisonError::into_inner)
}

/// O que serve para qualquer imagem.
struct Press {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    /// No lugar do terceiro plano, quando a cor vem em um só.
    blank: wgpu::TextureView,
}

impl Press {
    fn new(device: &wgpu::Device, target: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("visor"),
            source: wgpu::ShaderSource::Wgsl(include_str!("viewer.wgsl").into()),
        });
        let entry = |binding, visibility, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty,
            count: None,
        };
        let buffer = wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let plane = wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        };
        let sampler = wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering);
        let fragment = wgpu::ShaderStages::FRAGMENT;
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("visor"),
            entries: &[
                entry(0, wgpu::ShaderStages::VERTEX_FRAGMENT, buffer),
                entry(1, fragment, sampler),
                entry(2, fragment, plane),
                entry(3, fragment, plane),
                entry(4, fragment, plane),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("visor"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("visor"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_corner"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..wgpu::PrimitiveState::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some(match target.is_srgb() {
                    true => "fs_linear",
                    false => "fs_gamma",
                }),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(target.into())],
            }),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("visor"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..wgpu::SamplerDescriptor::default()
        });
        let blank = texture(device, wgpu::TextureFormat::R8Unorm, 1, 1);
        Self {
            pipeline,
            layout,
            sampler,
            blank: view(&blank),
        }
    }
}

fn texture(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
    width: u32,
    height: u32,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("visor"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

fn view(texture: &wgpu::Texture) -> wgpu::TextureView {
    texture.create_view(&wgpu::TextureViewDescriptor::default())
}

/// Bytes de cada amostra de um plano: U e V juntos ocupam dois.
const fn sample(layout: Layout, plane: usize) -> usize {
    match (layout, plane) {
        (Layout::Nv12, 1) => 2,
        _ => 1,
    }
}

/// Se os planos têm mesmo o que a placa vai ler, e cabem nela. Um pedido inválido a ela derrubaria o programa.
fn is_whole(picture: &Picture, limit: u32) -> bool {
    let Picture {
        width,
        height,
        layout,
        ..
    } = *picture;
    let sides = 1..=limit;
    sides.contains(&width)
        && sides.contains(&height)
        && (0..layout.planes()).all(|plane| {
            let (row, rows) = layout.size(plane, width, height);
            let Plane { bytes, stride } = picture.planes.plane(plane);
            stride >= row
                && stride.is_multiple_of(sample(layout, plane))
                && u32::try_from(stride).is_ok()
                && bytes.len() >= stride * (rows - 1) + row
        })
}

/// Uma imagem copiada para a placa de vídeo.
struct Film {
    /// Qual delas está na placa, e de que tela veio.
    shown: Option<(Screen, u64)>,
    size: (u32, u32),
    layout: Layout,
    colors: Colors,
    textures: Vec<wgpu::Texture>,
    place: wgpu::Buffer,
    group: wgpu::BindGroup,
}

impl Film {
    fn new(press: &Press, device: &wgpu::Device, picture: &Picture) -> Self {
        let Picture {
            width,
            height,
            layout,
            colors,
            ..
        } = *picture;
        let textures: Vec<_> = (0..layout.planes())
            .map(|plane| {
                let (row, rows) = layout.size(plane, width, height);
                let sample = sample(layout, plane);
                let format = match sample {
                    1 => wgpu::TextureFormat::R8Unorm,
                    _ => wgpu::TextureFormat::Rg8Unorm,
                };
                texture(device, format, (row / sample) as u32, rows as u32)
            })
            .collect();
        let views: Vec<_> = textures.iter().map(view).collect();
        let place = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("visor"),
            size: Place::SIZE,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let plane = |n: usize| {
            let view = views.get(n).unwrap_or(&press.blank);
            wgpu::BindingResource::TextureView(view)
        };
        let resources = [
            place.as_entire_binding(),
            wgpu::BindingResource::Sampler(&press.sampler),
            plane(0),
            plane(1),
            plane(2),
        ];
        let entries: Vec<_> = (0..)
            .zip(resources)
            .map(|(binding, resource)| wgpu::BindGroupEntry { binding, resource })
            .collect();
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("visor"),
            layout: &press.layout,
            entries: &entries,
        });
        Self {
            shown: None,
            size: (width, height),
            layout,
            colors,
            textures,
            place,
            group,
        }
    }

    fn is_for(&self, picture: &Picture) -> bool {
        self.size == (picture.width, picture.height) && self.layout == picture.layout
    }

    fn copy(&mut self, queue: &wgpu::Queue, picture: &Picture) {
        for (n, texture) in self.textures.iter().enumerate() {
            let Plane { bytes, stride } = picture.planes.plane(n);
            let layout = wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(stride as u32),
                rows_per_image: None,
            };
            queue.write_texture(texture.as_image_copy(), bytes, layout, texture.size());
        }
        self.colors = picture.colors;
    }
}

/// O que muda entre um desenho e outro da mesma imagem.
struct Place {
    at: Rect,
    window: [u32; 2],
}

impl Place {
    /// Tamanho da estrutura de mesmo nome em `viewer.wgsl`.
    const SIZE: u64 = 96;

    fn bytes(&self, film: &Film) -> Vec<u8> {
        let window = Vec2::from(self.window.map(|side| side as f32));
        let across = |x: f32| x / window.x * 2.0 - 1.0;
        let down = |y: f32| 1.0 - y / window.y * 2.0;
        let at = self.at;
        let edges = [
            across(at.left()),
            down(at.top()),
            across(at.right()),
            down(at.bottom()),
        ];
        let rows = film.colors.to_rgb().into_iter().flatten();
        let pixel = [1.0 / at.width(), 1.0 / at.height()];
        let taps = |source: u32, side: f32| {
            let shrunk = (source as f32 / side).ceil() as u32;
            shrunk.clamp(1, MOST_TAPS)
        };
        let taps = [
            taps(film.size.0, at.width()),
            taps(film.size.1, at.height()),
        ];
        let split = u32::from(film.layout == Layout::I420);
        let floats = edges.into_iter().chain(rows).chain(pixel);
        let words = floats.map(f32::to_bits).chain(taps).chain([split, 0, 0, 0]);
        words.flat_map(u32::to_ne_bytes).collect()
    }
}

/// O pedido de desenhar a imagem, feito a cada quadro da janela.
struct Drawing {
    shelf: Shelf,
    screen: Screen,
    /// Tamanho da imagem quando o lugar dela foi calculado.
    size: (u32, u32),
    /// Onde ela fica, em pixels da janela.
    at: Rect,
}

impl CallbackTrait for Drawing {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        window: &ScreenDescriptor,
        _: &mut wgpu::CommandEncoder,
        resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let Some(press) = resources.get::<Press>() else {
            return Vec::new();
        };
        let mut film = lock(&self.shelf);
        let Some((number, picture)) = self.screen.latest() else {
            *film = None;
            return Vec::new();
        };
        if !is_whole(&picture, device.limits().max_texture_dimension_2d) {
            *film = None;
        } else if self.size == (picture.width, picture.height) {
            if !film.as_ref().is_some_and(|film| film.is_for(&picture)) {
                *film = Some(Film::new(press, device, &picture));
            }
            let latest = Some((self.screen.clone(), number));
            if let Some(film) = film.as_mut().filter(|film| film.shown != latest) {
                film.copy(queue, &picture);
                film.shown = latest;
            }
        }
        // Uma de outro tamanho chegou depois de o lugar ser calculado: fica para o próximo quadro, que já vem.
        if let Some(film) = &*film {
            let place = Place {
                at: self.at,
                window: window.size_in_pixels,
            };
            queue.write_buffer(&film.place, 0, &place.bytes(film));
        }
        Vec::new()
    }

    fn paint(
        &self,
        window: PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        resources: &CallbackResources,
    ) {
        let film = lock(&self.shelf);
        let (Some(press), Some(film)) = (resources.get::<Press>(), film.as_ref()) else {
            return;
        };
        // As contas são sobre a janela inteira. O recorte da área continua valendo.
        let [width, height] = window.screen_size_px.map(|side| side as f32);
        pass.set_viewport(0.0, 0.0, width, height, 0.0, 1.0);
        pass.set_pipeline(&press.pipeline);
        pass.set_bind_group(0, &film.group, &[]);
        pass.draw(0..4, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use egui::mutex::RwLock;
    use egui::{Pos2, Ui, pos2};
    use egui_kittest::Harness;
    use egui_kittest::wgpu::{WgpuTestRenderer, create_render_state, default_wgpu_setup};
    use egui_wgpu::{Renderer, RendererOptions};
    use kkvm_lab::scene;
    use kkvm_media::{Matrix, Watching};

    use super::*;

    fn space(corner: Pos2, width: f32, height: f32) -> Rect {
        Rect::from_min_size(corner, vec2(width, height))
    }

    /// Uma janela que só tem a imagem, neste espaço dela.
    type Stand = Harness<'static, (Viewer, Screen, Rect)>;

    /// Desenhada pela placa de vídeo da máquina, ou por quem faz as vezes dela.
    fn stand(target: wgpu::TextureFormat, screen: Screen) -> Stand {
        let mut state = create_render_state(default_wgpu_setup(), RendererOptions::PREDICTABLE);
        let renderer = Renderer::new(&state.device, target, RendererOptions::PREDICTABLE);
        state.target_format = target;
        state.renderer = Arc::new(RwLock::new(renderer));
        install_viewer(&state);
        println!("Quem desenha: {:?}", state.adapter.get_info());
        let show = |ui: &mut Ui, (viewer, screen, within): &mut (Viewer, Screen, Rect)| {
            viewer.show(ui.painter(), screen, *within, 1.0);
            viewer.settle();
        };
        Harness::builder()
            .with_size(vec2(1_000.0, 700.0))
            .renderer(WgpuTestRenderer::from_render_state(state))
            .build_ui_state(show, (Viewer::default(), screen, Rect::ZERO))
    }

    /// Com qualquer codificação de cor, ampliada, reduzida ou do tamanho de uma miniatura.
    #[test]
    #[ignore = "precisa de um adaptador gráfico, mesmo que por software"]
    fn a_placa_desenha_a_imagem_que_chegou() {
        const SIZE: (u32, u32) = (640, 360);
        let rooms = [
            (650.0, 370.0),
            (960.0, 600.0),
            (500.0, 500.0),
            (150.0, 90.0),
        ];
        let mut ways = Vec::new();
        for layout in [Layout::Nv12, Layout::I420] {
            for matrix in [Matrix::Bt601, Matrix::Bt709] {
                ways.extend([false, true].map(|full| (layout, Colors { matrix, full })));
            }
        }
        let mut number = 0;
        for target in [
            wgpu::TextureFormat::Rgba8Unorm,
            wgpu::TextureFormat::Rgba8UnormSrgb,
        ] {
            let (watching, reel) = Watching::new(|| {});
            let mut stand = stand(target, watching.screen());
            for (layout, colors) in &ways {
                for (width, height) in rooms {
                    number += 1;
                    reel.show(scene::picture(SIZE, number, *layout, *colors));
                    let within = space(pos2(13.0, 21.0), width, height);
                    stand.state_mut().2 = within;
                    stand.step();
                    let image = stand.render().expect("imagem");
                    let at = fit(within, SIZE, 1.0);
                    let rgb = |x, y| {
                        let (x, y) = (at.left() as u32 + x, at.top() as u32 + y);
                        let [r, g, b, _] = image.get_pixel(x, y).0;
                        [r, g, b]
                    };
                    let size = (at.width() as u32, at.height() as u32);
                    let what = format!("{target:?}, {layout:?}, {colors:?} em {size:?}");
                    assert_eq!(scene::read(size, rgb), Ok(number), "{what}");
                }
            }
        }
    }

    #[test]
    #[ignore = "precisa de um adaptador gráfico, mesmo que por software"]
    fn no_tamanho_original_cada_pixel_e_o_de_la_e_no_fim_nada_fica() {
        const SIZE: (u32, u32) = (320, 200);
        const ALL: usize = (SIZE.0 * SIZE.1) as usize;
        let pixels = || (0..SIZE.1).flat_map(|y| (0..SIZE.0).map(move |x| (x, y)));
        // Vizinhos sempre diferentes: qualquer mistura entre eles aparece.
        let shade = |(x, y): (u32, u32)| (x * 37 + y * 91) as u8;
        let neutral = (vec![128; ALL / 4], SIZE.0 as usize / 2);
        let light = (pixels().map(shade).collect(), SIZE.0 as usize);
        let grain = Picture {
            width: SIZE.0,
            height: SIZE.1,
            layout: Layout::I420,
            colors: Colors {
                matrix: Matrix::Bt601,
                full: true,
            },
            planes: Arc::new(vec![light, neutral.clone(), neutral]),
        };
        let (watching, reel) = Watching::new(|| {});
        let mut stand = stand(wgpu::TextureFormat::Rgba8Unorm, watching.screen());
        let within = space(pos2(40.0, 60.0), 333.0, 209.0);
        stand.state_mut().2 = within;
        let corner = fit(within, SIZE, 1.0).min;
        // Quantos pixels são os da imagem, e quantos são só o fundo da janela.
        let mut look = || {
            stand.step();
            let image = stand.render().expect("imagem");
            let mut found = [0, 0];
            for (x, y) in pixels() {
                let seen = image.get_pixel(corner.x as u32 + x, corner.y as u32 + y);
                let same = seen.0[..3].iter().all(|v| v.abs_diff(shade((x, y))) <= 1);
                found[0] += usize::from(same);
                found[1] += usize::from(seen == image.get_pixel(0, 0));
            }
            found
        };
        assert_eq!(look()[1], ALL);
        reel.show(grain.clone());
        assert_eq!(look()[0], ALL);
        // Uma malformada não derruba nada, e tampouco deixa a anterior parecer atual.
        reel.show(Picture {
            width: SIZE.0 + 2,
            ..grain.clone()
        });
        assert_eq!(look()[1], ALL);
        reel.show(grain);
        assert_eq!(look()[0], ALL);
        drop(watching);
        assert_eq!(look()[1], ALL);
    }

    #[test]
    fn a_imagem_cabe_inteira_sem_deformar_e_em_pixels_inteiros() {
        let pictures = [(1_920, 1_080), (1_080, 1_920), (1_600, 1_200), (640, 360)];
        let rooms = [
            (720.0, 560.0),
            (420.0, 230.0),
            (1_366.4, 640.7),
            (333.3, 900.9),
        ];
        for scale in [1.0, 1.25, 1.5, 2.0] {
            for (width, height) in rooms {
                let within = space(pos2(11.2, 47.6), width, height);
                let room = (within * scale).round();
                for size in pictures {
                    let at = fit(within, size, scale);
                    let place = format!("{size:?} em {room:?}: {at:?}");
                    assert!(room.contains_rect(at), "{place}");
                    for side in [at.left(), at.top(), at.right(), at.bottom()] {
                        assert_eq!(side, side.round(), "{place}");
                    }
                    // Encosta em dois lados, a menos que esteja no tamanho original. O que sobra, sobra igual.
                    let spare = room.size() - at.size();
                    let original = at.size() == vec2(size.0 as f32, size.1 as f32);
                    assert!(original || spare.min_elem() <= 0.0, "{place}");
                    assert!(
                        (at.center() - room.center()).abs().max_elem() <= 0.5,
                        "{place}"
                    );
                    // Arredondar um lado muda a forma em menos de um pixel.
                    let expected = at.width() * size.1 as f32 / size.0 as f32;
                    let other = at.height() * size.0 as f32 / size.1 as f32;
                    let off = (expected - at.height())
                        .abs()
                        .min((other - at.width()).abs());
                    assert!(off <= 1.0, "{place}");
                }
            }
        }
    }

    /// Ampliar um pouquinho borraria todo o texto sem ninguém ganhar tamanho.
    #[test]
    fn perto_do_tamanho_original_a_imagem_fica_nele() {
        let size = (1_920, 1_080);
        let within = space(pos2(0.0, 40.0), 2_000.0, 1_100.0);
        assert_eq!(fit(within, size, 1.0).size(), vec2(1_920.0, 1_080.0));
        let within = space(pos2(0.0, 40.0), 2_560.0, 1_330.0);
        assert_eq!(fit(within, size, 1.0).height(), 1_330.0);
        let within = space(pos2(0.0, 40.0), 1_900.0, 1_100.0);
        assert_eq!(fit(within, size, 1.0).width(), 1_900.0);
    }

    fn picture(layout: Layout, strides: [usize; 3], missing: usize) -> Picture {
        let (width, height) = (6, 4);
        let planes: Vec<_> = (0..layout.planes())
            .map(|plane| {
                let (row, rows) = layout.size(plane, width, height);
                let stride = strides[plane];
                (vec![0; stride * (rows - 1) + row - missing], stride)
            })
            .collect();
        Picture {
            width,
            height,
            layout,
            colors: Colors {
                matrix: Matrix::Bt709,
                full: false,
            },
            planes: Arc::new(planes),
        }
    }

    #[test]
    fn uma_imagem_malformada_nunca_chega_a_placa() {
        use Layout::{I420, Nv12};
        for good in [
            picture(Nv12, [6, 6, 0], 0),
            picture(Nv12, [64, 64, 0], 0),
            picture(I420, [6, 3, 3], 0),
            picture(I420, [7, 5, 5], 0),
        ] {
            assert!(is_whole(&good, 4_096));
            assert!(!is_whole(&good, 5));
        }
        for bad in [
            picture(Nv12, [6, 6, 0], 1),
            picture(I420, [6, 3, 3], 1),
            picture(Nv12, [6, 7, 0], 0),
            Picture {
                height: 0,
                ..picture(Nv12, [6, 6, 0], 0)
            },
        ] {
            assert!(!is_whole(&bad, 4_096));
        }
    }

    #[test]
    fn o_motor_so_ouve_quando_o_tamanho_ou_a_imagem_muda() {
        let (watching, reel) = Watching::new(|| {});
        let (next, next_reel) = Watching::new(|| {});
        next_reel.show(picture(Layout::Nv12, [6, 6, 0], 0));
        let ctx = Context::default();
        let mut viewer = Viewer::default();
        let mut see = |screen: Option<&Screen>, width| {
            let mut said = None;
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                let within = space(Pos2::ZERO, width, 400.0);
                let place = screen.and_then(|s| viewer.show(ui.painter(), s, within, 2.0));
                said = Some((place.is_some(), viewer.settle()));
            });
            // Nada desenha aqui, e a biblioteca pede que isso seja dito.
            output.textures_delta.clear();
            said.expect("quadro")
        };
        let screen = watching.screen();
        assert_eq!(see(None, 600.0), (false, None));
        // Escolhida, mas nenhuma imagem apareceu ainda.
        assert_eq!(see(Some(&screen), 600.0), (false, None));
        reel.show(picture(Layout::Nv12, [6, 6, 0], 0));
        let whole = [300 * 256, 200 * 256];
        assert_eq!(see(Some(&screen), 600.0), (true, Some(whole)));
        assert_eq!(see(Some(&screen), 600.0), (true, None));
        assert_eq!(
            see(Some(&screen), 300.0),
            (true, Some([150 * 256, 100 * 256]))
        );
        // Outra sessão: o motor esqueceu o que sabia da anterior.
        let next = next.screen();
        assert_eq!(
            see(Some(&next), 300.0),
            (true, Some([150 * 256, 100 * 256]))
        );
        assert_eq!(see(None, 300.0), (false, Some([0, 0])));
        assert_eq!(see(None, 300.0), (false, None));
    }
}
