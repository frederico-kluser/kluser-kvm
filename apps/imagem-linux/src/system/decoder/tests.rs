use std::sync::Arc;

use super::super::encoder::tests::clip;
use super::*;
use kkvm_lab::scene;
use kkvm_media::Picture;
use kkvm_media_linux::slots::SIZE;

#[test]
fn um_quadro_entra_e_a_cena_dele_sai() {
    for format in [Format::H264, Format::Vp8] {
        let frames = clip(format);
        let mut opener = Opener::new(format);
        let mut slot = vec![0; SIZE];
        for (n, (_, bytes)) in (1..).zip(frames.0) {
            let image = opener.decode(&bytes, &mut slot).expect("imagem");
            assert!(opener.kind().is_some());
            let Image {
                width,
                height,
                colors,
                layout,
            } = image;
            assert_eq!((width, height), (640, 360));
            let parts = plan(layout, width, height).unwrap();
            let planes: Vec<_> = parts
                .iter()
                .enumerate()
                .map(|(plane, &(start, row))| {
                    let (_, rows) = layout.size(plane, width, height);
                    (slot[start..start + row * rows].to_vec(), row)
                })
                .collect();
            let picture = Picture {
                width,
                height,
                colors,
                layout,
                planes: Arc::new(planes),
            };
            assert_eq!(
                scene::read((width, height), |x, y| picture.rgb(x, y)),
                Ok(n),
                "{format:?}"
            );
        }
    }
}

#[test]
fn um_quadro_dependente_nao_abre_a_sequencia() {
    for format in [Format::H264, Format::Vp8] {
        let frames = clip(format);
        let mut opener = Opener::new(format);
        let mut slot = vec![0; SIZE];
        assert!(opener.decode(&[], &mut slot).is_none());
        assert!(opener.decode(&frames.0[1].1, &mut slot).is_none());
        assert!(opener.decode(&frames.0[6].1, &mut slot).is_some());
    }
}
