// Converte a imagem de luz e cor para RGB e a ajusta ao tamanho dela na janela.

struct Place {
    // Esquerda, topo, direita e base, de -1 a 1 na janela inteira.
    edges: vec4f,
    // R, G e B: quanto pesam Y, U e V, e uma constante.
    rows: array<vec4f, 3>,
    // Um pixel da janela, em frações da imagem.
    pixel: vec2f,
    // Amostras por pixel da janela em cada direção: mais de uma quando a imagem encolhe.
    taps: vec2u,
    // Se U e V vêm em planos separados.
    split: u32,
}

@group(0) @binding(0) var<uniform> place: Place;
@group(0) @binding(1) var soft: sampler;
@group(0) @binding(2) var light: texture_2d<f32>;
@group(0) @binding(3) var first: texture_2d<f32>;
@group(0) @binding(4) var second: texture_2d<f32>;

struct Corner {
    @builtin(position) position: vec4f,
    @location(0) uv: vec2f,
}

@vertex
fn vs_corner(@builtin(vertex_index) index: u32) -> Corner {
    let uv = vec2f(f32(index & 1u), f32(index >> 1u));
    return Corner(vec4f(mix(place.edges.xy, place.edges.zw, uv), 0.0, 1.0), uv);
}

// O NV12 já traz as duas cores no mesmo plano. Só o I420 exige ler o outro.
fn read_at(uv: vec2f) -> vec3f {
    let y = textureSampleLevel(light, soft, uv, 0.0).r;
    let color = textureSampleLevel(first, soft, uv, 0.0).rg;
    if (place.split == 1u) {
        return vec3f(y, color.r, textureSampleLevel(second, soft, uv, 0.0).r);
    }
    return vec3f(y, color);
}

fn filtered(uv: vec2f) -> vec3f {
    // No tamanho original e ao ampliar, a única amostra é o centro do pixel.
    if (all(place.taps == vec2u(1u))) {
        return read_at(uv);
    }
    var yuv = vec3f(0.0);
    for (var row = 0u; row < place.taps.y; row++) {
        for (var column = 0u; column < place.taps.x; column++) {
            let inside = (vec2f(f32(column), f32(row)) + 0.5) / vec2f(place.taps) - 0.5;
            yuv += read_at(uv + inside * place.pixel);
        }
    }
    return yuv / f32(place.taps.x * place.taps.y);
}

fn color_at(uv: vec2f) -> vec3f {
    let mean = vec4f(filtered(uv), 1.0);
    let rgb = vec3f(
        dot(place.rows[0], mean),
        dot(place.rows[1], mean),
        dot(place.rows[2], mean),
    );
    return clamp(rgb, vec3f(0.0), vec3f(1.0));
}

@fragment
fn fs_gamma(spot: Corner) -> @location(0) vec4f {
    return vec4f(color_at(spot.uv), 1.0);
}

// Para uma janela que ainda vai aplicar a curva do sRGB.
@fragment
fn fs_linear(spot: Corner) -> @location(0) vec4f {
    let color = color_at(spot.uv);
    let low = color / 12.92;
    let high = pow((color + 0.055) / 1.055, vec3f(2.4));
    return vec4f(select(high, low, color <= vec3f(0.04045)), 1.0);
}
