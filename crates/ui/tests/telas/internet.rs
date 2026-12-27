//! Uma sessão online pelas duas telas. Só a origem local é fornecida pela bancada.
//! O sinalizador é o do produto e tanto o vídeo quanto a entrada são sintéticos.

use kkvm_engine::ServerProfile;
use kkvm_signal::files::Folder;
use kkvm_signal::service::{Service, Settings};
use kkvm_signal::{Listener, serve};
use kkvm_workbench::EXIT;
use kkvm_workbench::room::{A, B, Room};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn convite_online_com_imagem_e_saida_pelas_duas_telas() {
    let mut room = Room::paired();
    let temp = tempfile::tempdir().unwrap();
    let folder = Folder::open(temp.path()).unwrap();
    let [a, b] = [A, B].map(|i| room[i].computer.id);
    folder
        .edit(|registry| {
            registry.register(a, "Mesa")?;
            registry.register(b, "Sala")?;
            registry.allow(a, b)
        })
        .unwrap();
    let listener = Listener::bind(0).await.unwrap();
    let port = listener.port().unwrap();
    let service = Service::new(Settings {
        origin: ServerProfile::loopback(port, None)
            .unwrap()
            .origin()
            .to_owned(),
        folder,
        stun: Vec::new(),
        relay: None,
    })
    .unwrap();
    let server = tokio::spawn(serve(listener, service, std::future::pending()));

    for who in [B, A] {
        room.click(who, "Internet");
        room.sees(who, "Entrar no servidor");
        room[who].enter_loopback(ServerProfile::loopback(port, None).unwrap());
        room.sees(who, "Nenhum par visível");
        assert!(!room[who].computer.projector.is_asking());
    }
    room.click(B, "Ficar visível por 2 minutos");
    room.sees(B, "Visível para seus pares");
    room.click(A, "Atualizar pares");
    room.sees(A, "Controlar: Sala");
    room.click(A, "Pedir também a imagem da tela");
    room.click(A, "Controlar: Sala");
    room.sees(B, "Mesa quer usar este computador");
    room.sees(B, "revela o endereço");
    assert!(!room[B].computer.projector.is_asking());
    room.click(B, "Imagem da tela");
    room.click(B, "Permitir");
    room.chooses(B);
    room.rehearse(A);
    assert_eq!(room[A].is_on("Começar a controlar"), Some(false));
    room[B].computer.show(0);
    room.sees(B, "A imagem desta tela aparece em Mesa.");
    room.start(A, B);
    for who in [A, B] {
        room.sees(who, "Internet · direta");
    }
    assert!(room.picture(A, B).is_some());
    room.types(A, B);
    room[A].computer.desk.tap(EXIT);
    room.sees(A, "Você encerrou o controle.");
    room.sees(B, "Mesa encerrou o controle.");
    for who in [A, B] {
        room.click(who, "Fechar");
        room.click(who, "Internet");
        room.sees(who, "Entrar no servidor");
        assert!(!room[who].computer.projector.is_asking());
        assert!(room[who].computer.desk.pressed().is_empty());
    }
    server.abort();
    let _ = server.await;
}
