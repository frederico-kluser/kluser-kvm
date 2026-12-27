//! Uma sessão nova e uma única escolha explícita. O portal não recebe token para restaurá-la.
use ashpd::desktop::screencast::{
    CursorMode, Screencast, SelectSourcesOptions, SourceType, Stream,
};
use ashpd::desktop::{PersistMode, ResponseError};
use ashpd::{Error, PortalError};
use futures_util::StreamExt;
use kkvm_media::{Area, End};

use super::Choice;
use crate::flow::Sign;

fn end(error: Error) -> End {
    match error {
        Error::Response(ResponseError::Cancelled)
        | Error::Portal(PortalError::Cancelled(_) | PortalError::WindowDestroyed(_)) => {
            End::Cancelled
        }
        Error::Portal(PortalError::NotAllowed(_)) => End::Denied,
        _ => End::Failed,
    }
}

/// Sem coordenadas certas o ponteiro continua relativo.
fn area(stream: &Stream) -> Option<Area> {
    let (x, y) = stream.position()?;
    let (width, height) = stream.size()?;
    (width > 0 && height > 0).then_some(Area {
        x,
        y,
        width: width as u32,
        height: height as u32,
    })
}

pub(super) async fn choose(ready: impl FnOnce(Choice), warn: impl FnOnce(Sign)) -> Result<(), End> {
    let portal = Screencast::new().await.map_err(|_| End::Unsupported)?;
    if !portal
        .available_source_types()
        .await
        .map_err(end)?
        .contains(SourceType::MONITOR)
    {
        return Err(End::Unsupported);
    }
    let mut options = SelectSourcesOptions::default()
        .set_sources(SourceType::MONITOR)
        .set_multiple(false);
    if portal.version() >= 4 {
        options = options.set_persist_mode(PersistMode::DoNot);
    }
    if portal.version() >= 2
        && portal
            .available_cursor_modes()
            .await
            .map_err(end)?
            .contains(CursorMode::EMBEDDED)
    {
        options = options.set_cursor_mode(CursorMode::EMBEDDED);
    }
    let session = portal
        .create_session(Default::default())
        .await
        .map_err(end)?;
    // Ouvir antes de pedir a escolha: um cancelamento pode vir junto com a resposta.
    let mut closed = session.receive_closed().await.map_err(end)?;
    let opening = async {
        portal
            .select_sources(&session, options)
            .await
            .map_err(end)?
            .response()
            .map_err(end)?;
        let selected = portal
            .start(&session, None, Default::default())
            .await
            .map_err(end)?
            .response()
            .map_err(end)?;
        let [stream] = selected.streams() else {
            return Err(End::Cancelled);
        };
        if stream
            .source_type()
            .is_some_and(|kind| kind != SourceType::MONITOR)
        {
            return Err(End::Denied);
        }
        let remote = portal
            .open_pipe_wire_remote(&session, Default::default())
            .await
            .map_err(end)?;
        Ok(Choice {
            node: stream.pipe_wire_node_id(),
            serial: stream.pipewire_serial(),
            area: area(stream),
            remote,
        })
    };
    let choice = tokio::select! {
        biased;
        ended = closed.next() => return Err(if ended.is_some() { End::Cancelled } else { End::Failed }),
        result = opening => result?,
    };
    ready(choice);
    warn(if closed.next().await.is_some() {
        Sign::Closed
    } else {
        Sign::Broken
    });
    Ok(())
}
