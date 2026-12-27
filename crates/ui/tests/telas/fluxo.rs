//! O caminho inteiro de cada pessoa, só com o que está escrito nos botões.

use std::time::Duration;

use egui::Key;
use kkvm_platform::SessionKind;
use kkvm_session::Limits;
use kkvm_workbench::room::{A, B, Room};
use kkvm_workbench::{A as KEY_A, EXIT, press, release};

#[test]
fn controlar_voltar_e_trocar_os_papeis() {
    let mut room = Room::paired();
    room.connect(A, B);
    room.begin(A, B);
    room.sees(A, "F8 para voltar");
    for who in [A, B] {
        room.sees(who, "Rede local · 0:0");
    }
    room.sees(B, "A imagem da tela não é compartilhada.");
    room.types(A, B);
    // Quem controla volta pela tecla.
    room[A].computer.desk.tap(EXIT);
    room.sees(A, "Você encerrou o controle.");
    room.sees(B, "Mesa encerrou o controle.");
    for who in [A, B] {
        room.click(who, "Fechar");
        room.until("aviso fechado", |room| !room[who].shows("encerrou"));
    }

    room.connect(B, A);
    room.begin(B, A);
    room.types(B, A);
    // Quem é controlado retoma pelo botão.
    room.click(A, "Encerrar");
    room.sees(A, "Você encerrou o controle.");
    room.sees(B, "Mesa encerrou o controle.");
}

#[test]
fn parear_comparando_o_numero() {
    let mut room = Room::strangers();
    let address = room.meet(A, B);
    // O nome só aparece depois de conferida a chave.
    room.sees(A, "Ainda não pareado");
    room.click(A, &format!("Parear: {address}"));
    room.sees(A, "Parear com Sala");
    room.sees(B, "Parear com Mesa");
    let number = room[A].number();
    assert_eq!(number.len(), 12);
    assert_eq!(number, room[B].number());

    room.click(B, "É igual");
    room.sees(B, "Falta a confirmação no outro computador.");
    room.click(A, "É igual");
    room.sees(A, "Sala está pareado com este computador.");
    room.sees(B, "Mesa está pareado com este computador.");
    // O par novo já pode ser usado, sem abrir a recepção outra vez.
    room.sees(B, "Visível como");
    room.sees(A, "Pronto para receber");
    room.click(A, "Controlar: Sala");
    room.sees(B, "Mesa quer usar este computador");
}

#[test]
fn numero_diferente_nao_pareia() {
    let mut room = Room::strangers();
    let address = room.meet(A, B);
    room.click(A, &format!("Parear: {address}"));
    room.sees(B, "Parear com Mesa");
    room.click(A, "É igual");
    room.click(B, "É diferente");
    room.until("fim em A", |room| room[A].number().is_empty());
    for who in [A, B] {
        room.click(who, "Ajustes");
        room.sees(who, "O pareamento começa na aba Controlar.");
    }
}

#[test]
fn recusar_ou_desistir_devolve_os_dois_ao_inicio() {
    let mut room = Room::paired();
    room.ask(A, B);
    room.click(B, "Recusar");
    room.sees(A, "O pedido foi recusado no outro computador.");
    room.sees(B, "Você recusou o pedido de Mesa.");

    room.ask(A, B);
    room.click(A, "Cancelar");
    room.sees(A, "Você cancelou a sessão.");
    room.sees(B, "Mesa cancelou a sessão.");

    // Esc faz o mesmo que o botão de sair, antes do controle.
    room.connect(A, B);
    room.key(B, Key::Escape);
    room.sees(B, "Você cancelou a sessão.");
    room.sees(A, "Sala cancelou a sessão.");
}

#[test]
fn a_imagem_da_tela_e_recusada_sem_recusar_o_controle() {
    let mut room = Room::paired();
    room.click(A, "Pedir também a imagem da tela");
    room.ask(A, B);
    assert_eq!(room[B].is_on("Imagem da tela"), Some(true));
    room.click(B, "Permitir");
    room.sees(A, "Teclado e mouse permitidos.");
    room.begin(A, B);
    room.types(A, B);
}

#[test]
fn a_imagem_da_tela_so_vai_se_a_pessoa_marcar() {
    let mut room = Room::paired();
    room.connect_with_image(A, B);
    room.sees(A, "A pessoa em Sala está escolhendo o que mostrar.");
    room.sees(B, "Escolha o que mostrar na janela do sistema.");

    // Uma tecla comprovada não basta: falta a pessoa de lá.
    room.rehearse(A);
    assert_eq!(room[A].is_on("Começar a controlar"), Some(false));

    // Alguns sistemas não dizem que lugar está sendo mostrado. O ponteiro anda solto, como sem a imagem.
    room[B].computer.projector.choose(None);
    room.sees(A, "A imagem está chegando.");
    room.sees(B, "A imagem desta tela aparece em Mesa.");
    room.start(A, B);
    assert!(room.picture(A, B).is_some());
    room.types(A, B);
    // Quem é visto para quando quiser, e o controle segue.
    room.click(B, "Parar de mostrar a tela");
    room.sees(B, "A imagem da tela não é compartilhada.");
    room.sees(A, "Sala deixou de mostrar a tela.");
    assert_eq!(room.picture(A, B), None);
    room.types(A, B);
}

/// Ninguém continua às cegas, nem de volta sozinho.
#[test]
fn a_imagem_que_cai_encerra_e_seguir_sem_ela_e_outro_pedido() {
    let mut room = Room::paired();
    room.connect_with_image(A, B);
    room[B].computer.show(0);
    room.begin(A, B);
    room.types(A, B);
    room[A].computer.projector.break_decoder();
    room.sees(A, "O controle foi encerrado.");
    assert_eq!(room.picture(A, B), None);
    // Aqui cada recepção usa outra porta. No programa ela é fixa, e basta o outro ficar visível.
    room.meet(A, B);
    room.sees(A, "Pronto para receber");
    room.click(A, "Controlar sem a imagem");
    room.sees(B, "Mesa quer usar este computador");
    assert_eq!(room[B].is_on("Imagem da tela"), None);
    room.click(B, "Permitir");
    room.sees(A, "Teclado e mouse permitidos.");
}

/// Uma janela ocupada em desenhar não atrasa a saída: quem decide é o processo de entrada, na hora.
#[test]
fn a_tecla_de_saida_nao_espera_a_janela() {
    let mut room = Room::paired();
    room.connect_with_image(A, B);
    room[B].computer.show(0);
    room.begin(A, B);
    room.types(A, B);
    // Entre a tecla e a volta do teclado, nenhuma das janelas dá uma volta.
    let desk = &room[A].computer.desk;
    desk.tap(EXIT);
    desk.tap(KEY_A);
    let exit = [press(EXIT), release(EXIT)];
    let own: Vec<_> = desk
        .seen()
        .into_iter()
        .filter(|s| !exit.contains(s))
        .collect();
    assert_eq!(own, [press(KEY_A), release(KEY_A)]);
    room.sees(A, "Você encerrou o controle.");
    assert_eq!(room[B].computer.desk.seen(), []);
}

#[test]
fn seguir_sem_a_imagem_ou_pedir_de_novo() {
    let mut room = Room::paired();
    room.connect_with_image(A, B);
    room.click(A, "Seguir sem a imagem");
    room.sees(A, "Você desligou a imagem.");
    room.sees(B, "A imagem da tela não é compartilhada.");

    room.click(A, "Pedir a imagem de novo");
    room.chooses(B);
    room.click(B, "Não mostrar a tela");
    room.sees(A, "Sala deixou de mostrar a tela.");
    // Quem disse não na própria janela não ouve o mesmo pedido outra vez.
    assert_eq!(room[A].is_on("Pedir a imagem de novo"), None);
    room.begin(A, B);
    room.types(A, B);
}

/// O que este computador não consegue fazer não aparece como escolha.
#[test]
fn sem_como_mostrar_nem_abrir_a_imagem_nada_e_oferecido() {
    let mut room = Room::with(|[_, b]| b.projector.speaks(&[], &[]));
    room.sees(B, "Controlar outro computador");
    assert_eq!(room[B].is_on("Pedir também a imagem da tela"), None);
    room.click(A, "Pedir também a imagem da tela");
    room.ask(A, B);
    assert_eq!(room[B].is_on("Imagem da tela"), None);
    room.sees(B, "este computador não consegue mostrá-la");
    room.click(B, "Permitir");
    room.sees(A, "Teclado e mouse permitidos.");
}

#[test]
fn sem_teclado_e_mouse_nao_ha_o_que_permitir() {
    let mut room = Room::paired();
    room.ask(A, B);
    room.click(B, "Teclado e mouse");
    std::thread::sleep(Duration::from_millis(100));
    room.turn();
    assert_eq!(room[B].is_on("Permitir"), Some(false));
}

/// Um clique ou uma tecla que já estava a caminho não autoriza nada.
#[test]
fn autorizar_espera_a_pessoa_ver_a_tela() {
    let mut room = Room::paired();
    room.ask(A, B);
    assert_eq!(room[B].is_on("Permitir"), Some(false));
    // Sair não espera.
    assert_eq!(room[B].is_on("Recusar"), Some(true));
    // Nenhum botão começa selecionado: Enter e espaço não fazem nada.
    room.until("botão ligado", |room| {
        room[B].is_on("Permitir") == Some(true)
    });
    for key in [Key::Enter, Key::Space] {
        room.key(B, key);
    }
    for _ in 0..20 {
        room.turn();
    }
    assert!(room[B].shows("quer usar este computador"));
}

/// Dois cliques seguidos pedem uma sessão só.
#[test]
fn clique_duplo_pede_uma_vez() {
    let mut room = Room::paired();
    room.meet(A, B);
    room.sees(A, "Pronto para receber");
    room.click(A, "Controlar: Sala");
    // O segundo clique pode cair no botão, ou já na tela seguinte.
    room.click_now(A, "Controlar: Sala");
    room.sees(B, "Mesa quer usar este computador");
    room.click(B, "Recusar");
    room.sees(A, "O pedido foi recusado");
    for _ in 0..50 {
        room.turn();
        std::thread::sleep(Duration::from_millis(4));
    }
    assert!(!room[B].shows("quer usar este computador"));
}

/// Em alguns sistemas só a própria janela vê a tecla antes do controle.
#[test]
fn testar_a_tecla_na_janela() {
    let mut room = Room::paired();
    room[A].computer.desk.rehearse_in_window();
    room.connect(A, B);
    room.click(A, "Testar a tecla");
    room.sees(A, "Com esta janela na frente, aperte e solte F8.");
    room.key(A, Key::F7);
    assert!(!room[A].shows("funciona neste teclado"));
    room.key(A, Key::F8);
    room.sees(A, "F8 funciona neste teclado.");
}

#[test]
fn perder_o_foco_devolve_o_controle() {
    let mut room = Room::on(SessionKind::WindowsDesktop);
    room.connect(A, B);
    room.begin(A, B);
    room.focus(A, false);
    room.sees(A, "A janela saiu da frente");
    room.sees(B, "Mesa encerrou o controle.");
}

/// No Wayland, a própria captura tira o foco da janela.
#[test]
fn a_captura_que_tira_o_foco_nao_encerra() {
    let mut room = Room::on(SessionKind::Wayland);
    room.connect(A, B);
    room.begin(A, B);
    room.focus(A, false);
    room.types(A, B);
    assert!(room[A].shows("Controlando Sala"));
}

/// O que quem controla digita também chega à janela de quem recebe, se ela estiver na frente. Isso não pode
/// apertar nenhum botão que autorize.
#[test]
fn quem_controla_nao_opera_a_janela_de_quem_recebe() {
    let mut room = Room::paired();
    room.connect(A, B);
    room.begin(A, B);
    for _ in 0..6 {
        for key in [Key::Tab, Key::Escape] {
            room.key(B, key);
        }
    }
    assert!(room[B].shows("está usando este computador"));
}

#[test]
fn o_prazo_do_pedido_aparece_e_vence() {
    let limits = Limits {
        validating: Duration::from_secs(2),
        ..Limits::default()
    };
    let mut room = Room::limited(limits);
    room.ask(A, B);
    room.sees(B, "Restam 0:0");
    room.sees(A, "Ninguém respondeu ao pedido no outro computador.");
    room.sees(B, "O pedido venceu sem resposta.");
}
