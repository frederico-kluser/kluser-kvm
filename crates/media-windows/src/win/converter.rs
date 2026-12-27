//! Da tela para o formato do codificador: NV12, BT.709 de 16 a 235, no tamanho pedido.
//!
//! É um desenho comum, e não o processador de vídeo da placa (`ID3D11VideoProcessor`): dá a mesma cor em toda
//! placa e sem placa, aceita HDR com o branco certo, e a imagem não passa pela memória do processador.

use std::ptr::null_mut;
use std::sync::OnceLock;

use windows::Win32::Foundation::E_POINTER;
use windows::Win32::Graphics::Direct3D::{
    D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, D3D_SHADER_MACRO, ID3DBlob,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_RENDER_TARGET, D3D11_BIND_VIDEO_ENCODER,
    D3D11_BUFFER_DESC, D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT, D3D11_FORMAT_SUPPORT_VIDEO_ENCODER,
    D3D11_RENDER_TARGET_VIEW_DESC, D3D11_RENDER_TARGET_VIEW_DESC_0, D3D11_RTV_DIMENSION_TEXTURE2D,
    D3D11_SAMPLER_DESC, D3D11_SUBRESOURCE_DATA, D3D11_TEX2D_RTV, D3D11_TEXTURE_ADDRESS_CLAMP,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_IMMUTABLE, D3D11_VIEWPORT, ID3D11Buffer, ID3D11PixelShader,
    ID3D11RenderTargetView, ID3D11SamplerState, ID3D11Texture2D, ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_NV12, DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R8G8_UNORM,
};
use windows::core::{PCSTR, Result, s, w};

use super::gpu::{Gpu, Size};
use super::library::{address, made};

/// Imagens prontas que podem estar em uso ao mesmo tempo. O codificador ainda pode ler uma quando a próxima é
/// desenhada.
const IMAGES: usize = 3;

const PROGRAM: &str = r"
Texture2D<float4> screen : register(t0);
SamplerState smooth : register(s0);

cbuffer Plan : register(b0) {
    float2 used;    // parte da textura que tem imagem
    float2 texel;   // um pixel da saída, na textura
    float2 spread;  // distância do centro até cada amostra, quando a imagem diminui
    float white;    // valor do branco comum em uma tela HDR
};

struct Corner {
    float4 position : SV_Position;
    float2 at : TEXCOORD;
};

Corner corner(uint n : SV_VertexID) {
    Corner c;
    float2 at = float2((n << 1) & 2, n & 2);
    c.position = float4(at * float2(2, -2) + float2(-1, 1), 0, 1);
    c.at = at * used;
    return c;
}

float3 look(float2 at) {
    float3 c = screen.SampleLevel(smooth, at, 0).rgb;
#ifdef HDR
    // A luz vem linear. O que passa do branco comum vira branco.
    c = saturate(c / white);
    c = c <= 0.0031308 ? 12.92 * c : 1.055 * pow(c, 1 / 2.4) - 0.055;
#endif
    return c;
}

static const float3 weights = float3(0.2126, 0.7152, 0.0722);

float light(Corner c) : SV_Target {
#ifdef SMALLER
    float2 other = float2(spread.x, -spread.y);
    float3 rgb = (look(c.at - spread) + look(c.at + spread) + look(c.at - other) + look(c.at + other)) / 4;
#else
    float3 rgb = look(c.at);
#endif
    return (16 + 219 * dot(rgb, weights)) / 255;
}

// A cor fica na coluna da esquerda de cada par e entre as duas linhas, como manda o H.264.
float2 color(Corner c) : SV_Target {
    float2 at = c.at - float2(texel.x / 2, 0);
    float2 side = float2(texel.x / 2, 0);
#ifdef SMALLER
    float2 below = float2(0, texel.y / 2);
    float3 rgb = (look(at - side - below) + look(at + side - below)
        + look(at - side + below) + look(at + side + below)) / 4;
#else
    float3 rgb = (look(at - side) + look(at + side)) / 2;
#endif
    float y = dot(rgb, weights);
    return (128 + 224 * float2((rgb.b - y) / 1.8556, (rgb.r - y) / 1.5748)) / 255;
}
";

type Compile = unsafe extern "system" fn(
    *const std::ffi::c_void,
    usize,
    PCSTR,
    *const D3D_SHADER_MACRO,
    *mut std::ffi::c_void,
    PCSTR,
    PCSTR,
    u32,
    u32,
    *mut *mut std::ffi::c_void,
    *mut *mut std::ffi::c_void,
) -> windows::core::HRESULT;

/// Compila uma parte do programa. `defines` liga trechos dele.
fn compile(entry: PCSTR, target: PCSTR, defines: &[PCSTR]) -> Result<Vec<u8>> {
    static COMPILE: OnceLock<Option<Compile>> = OnceLock::new();
    let compile = COMPILE.get_or_init(|| {
        let found = address(w!("d3dcompiler_47.dll"), s!("D3DCompile"))?;
        // SAFETY: o tipo é o de `D3DCompile` na documentação.
        Some(unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, Compile>(found) })
    });
    let compile = compile.ok_or(E_POINTER)?;
    let macros: Vec<_> = defines
        .iter()
        .map(|name| D3D_SHADER_MACRO {
            Name: *name,
            Definition: s!("1"),
        })
        .chain([D3D_SHADER_MACRO::default()])
        .collect();
    // SAFETY: o texto vai com o tamanho dele, a lista acaba em uma posição vazia, os nomes acabam em zero, e o
    // que volta é um `ID3DBlob`.
    let blob: ID3DBlob = unsafe {
        made(|out| {
            compile(
                PROGRAM.as_ptr().cast(),
                PROGRAM.len(),
                PCSTR::null(),
                macros.as_ptr(),
                null_mut(),
                entry,
                target,
                0,
                0,
                out,
                null_mut(),
            )
        })
    }?;
    // SAFETY: o resultado vive tanto quanto `blob`, e é copiado antes.
    let code = unsafe {
        std::slice::from_raw_parts(blob.GetBufferPointer().cast::<u8>(), blob.GetBufferSize())
    };
    Ok(code.to_vec())
}

/// O que muda o desenho.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plan {
    /// Parte da textura, a partir do canto de cima, que tem imagem.
    pub from: Size,
    /// Tamanho da textura.
    pub texture: Size,
    /// Tamanho da imagem pronta. Lados pares.
    pub to: Size,
    /// Valor do branco comum, se a tela está em HDR.
    pub white: Option<f32>,
}

/// Uma imagem pronta, e onde desenhá-la.
struct Target {
    texture: ID3D11Texture2D,
    light: Option<ID3D11RenderTargetView>,
    color: Option<ID3D11RenderTargetView>,
}

/// Desenha imagens com um plano fixo.
pub struct Converter {
    pub plan: Plan,
    corner: Option<ID3D11VertexShader>,
    light: Option<ID3D11PixelShader>,
    color: Option<ID3D11PixelShader>,
    smooth: Option<ID3D11SamplerState>,
    numbers: Option<ID3D11Buffer>,
    targets: Vec<Target>,
    /// Qual delas é a mais nova.
    last: usize,
}

impl Converter {
    pub fn new(gpu: &Gpu, plan: Plan) -> Result<Self> {
        let is_smaller = plan.from != plan.to;
        let defines: Vec<PCSTR> = [
            is_smaller.then_some(s!("SMALLER")),
            plan.white.is_some().then_some(s!("HDR")),
        ]
        .into_iter()
        .flatten()
        .collect();
        let corner = compile(s!("corner"), s!("vs_5_0"), &defines)?;
        let light = compile(s!("light"), s!("ps_5_0"), &defines)?;
        let color = compile(s!("color"), s!("ps_5_0"), &defines)?;
        let numbers = numbers(&plan);
        let mut new = Self {
            plan,
            corner: None,
            light: None,
            color: None,
            smooth: None,
            numbers: None,
            targets: Vec::new(),
            last: 0,
        };
        let sampler = D3D11_SAMPLER_DESC {
            Filter: D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT,
            AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
            MaxLOD: f32::MAX,
            ..Default::default()
        };
        let buffer = D3D11_BUFFER_DESC {
            ByteWidth: size_of_val(&numbers) as u32,
            Usage: D3D11_USAGE_IMMUTABLE,
            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
            ..Default::default()
        };
        let data = D3D11_SUBRESOURCE_DATA {
            pSysMem: numbers.as_ptr().cast(),
            ..Default::default()
        };
        let device = &gpu.device;
        // SAFETY: os programas foram compilados para estes estágios, e os números, copiados na chamada, têm o
        // tamanho dito.
        unsafe {
            device.CreateVertexShader(&corner, None, Some(&mut new.corner))?;
            device.CreatePixelShader(&light, None, Some(&mut new.light))?;
            device.CreatePixelShader(&color, None, Some(&mut new.color))?;
            device.CreateSamplerState(&sampler, Some(&mut new.smooth))?;
            device.CreateBuffer(&buffer, Some(&data), Some(&mut new.numbers))?;
        }
        new.targets = (0..IMAGES)
            .map(|_| target(gpu, plan.to))
            .collect::<Result<_>>()?;
        Ok(new)
    }

    /// Desenha a imagem que está em `screen` no lugar da mais antiga.
    pub fn draw(&mut self, gpu: &Gpu, screen: &ID3D11Texture2D) -> Result<()> {
        let mut source = None;
        // SAFETY: a textura está viva, e a chamada só escreve a vista dela.
        unsafe {
            gpu.device
                .CreateShaderResourceView(screen, None, Some(&mut source))
        }?;
        self.last = (self.last + 1) % IMAGES;
        let target = &self.targets[self.last];
        let parts = [
            (&target.light, &self.light, 1),
            (&target.color, &self.color, 2),
        ];
        // SAFETY: os objetos vivem até o fim da chamada, e a placa guarda uma referência aos que usa.
        gpu.alone(|context| unsafe {
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            context.VSSetShader(self.corner.as_ref(), None);
            context.VSSetConstantBuffers(0, Some(&[self.numbers.clone()]));
            context.PSSetConstantBuffers(0, Some(&[self.numbers.clone()]));
            context.PSSetShaderResources(0, Some(&[source]));
            context.PSSetSamplers(0, Some(&[self.smooth.clone()]));
            for (view, program, half) in parts {
                context.OMSetRenderTargets(Some(&[view.clone()]), None);
                context.RSSetViewports(Some(&[D3D11_VIEWPORT {
                    Width: (self.plan.to.0 / half) as f32,
                    Height: (self.plan.to.1 / half) as f32,
                    MaxDepth: 1.0,
                    ..Default::default()
                }]));
                context.PSSetShader(program.as_ref(), None);
                context.Draw(3, 0);
            }
            // Nada nosso fica preso à placa, senão a captura não teria a textura dela de volta.
            context.ClearState();
        });
        Ok(())
    }

    /// A imagem desenhada por último.
    pub fn image(&self) -> &ID3D11Texture2D {
        &self.targets[self.last].texture
    }
}

/// O plano, como o programa o lê: em grupos de quatro números.
fn numbers(plan: &Plan) -> [f32; 8] {
    let whole = |(width, height): Size| (width as f32, height as f32);
    let (from, texture, to) = (whole(plan.from), whole(plan.texture), whole(plan.to));
    let used = (from.0 / texture.0, from.1 / texture.1);
    let texel = (used.0 / to.0, used.1 / to.1);
    // Cada amostra já é a média de até quatro pixels vizinhos. As quatro ficam afastadas o bastante para
    // cobrir todos os que viram um só, sem pular nenhum nem pegar os de fora.
    let spread = |from: f32, to: f32, texture: f32| {
        let ratio = from / to;
        let pixels = if ratio < 2.0 {
            (ratio - 1.0) / 2.0
        } else {
            ratio / 4.0
        };
        pixels.max(0.0) / texture
    };
    [
        used.0,
        used.1,
        texel.0,
        texel.1,
        spread(from.0, to.0, texture.0),
        spread(from.1, to.1, texture.1),
        plan.white.unwrap_or(1.0),
        0.0,
    ]
}

fn target(gpu: &Gpu, size: Size) -> Result<Target> {
    let format = DXGI_FORMAT_NV12;
    // SAFETY: só pergunta.
    let support = unsafe { gpu.device.CheckFormatSupport(format) }?;
    let mut bind = D3D11_BIND_RENDER_TARGET;
    if support & D3D11_FORMAT_SUPPORT_VIDEO_ENCODER.0 as u32 != 0 {
        bind |= D3D11_BIND_VIDEO_ENCODER;
    }
    let texture = gpu
        .texture(size, format, bind, None)
        .or_else(|_| gpu.texture(size, format, D3D11_BIND_RENDER_TARGET, None))?;
    let view = |format: DXGI_FORMAT| {
        let description = D3D11_RENDER_TARGET_VIEW_DESC {
            Format: format,
            ViewDimension: D3D11_RTV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_RENDER_TARGET_VIEW_DESC_0 {
                Texture2D: D3D11_TEX2D_RTV { MipSlice: 0 },
            },
        };
        let mut view = None;
        // SAFETY: a textura está viva, e a chamada só escreve a vista dela.
        unsafe {
            gpu.device
                .CreateRenderTargetView(&texture, Some(&description), Some(&mut view))
        }?;
        Ok::<_, windows::core::Error>(view)
    };
    let (light, color) = (view(DXGI_FORMAT_R8_UNORM)?, view(DXGI_FORMAT_R8G8_UNORM)?);
    Ok(Target {
        texture,
        light,
        color,
    })
}

/// Tamanho de uma textura.
pub fn size_of(texture: &ID3D11Texture2D) -> Size {
    let mut description = D3D11_TEXTURE2D_DESC::default();
    // SAFETY: a chamada só escreve a descrição.
    unsafe { texture.GetDesc(&mut description) };
    (description.Width, description.Height)
}
