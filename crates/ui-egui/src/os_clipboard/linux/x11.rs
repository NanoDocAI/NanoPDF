//! ICCCM selection owner, including bounded INCR transfers for large representations.
//! All protocol calls use x11rb's safe Rust client; no native pointers enter the app.

use super::Bundle;
use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use x11rb::{
    connection::{Connection, RequestConnection},
    protocol::{
        Event,
        xproto::{self, Atom, AtomEnum, ConnectionExt, EventMask, PropMode, Property, SelectionNotifyEvent, SelectionRequestEvent, Window},
    },
    rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
};

const MAX_TRANSFERS: usize = 32;
const TRANSFER_TIMEOUT: Duration = Duration::from_secs(5);

pub(crate) struct Owner {
    stop: Arc<AtomicBool>,
}

impl Drop for Owner {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

impl Owner {
    pub(super) fn start(data: Bundle) -> Result<Self, String> {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let stop = Arc::new(AtomicBool::new(false));
        let worker_stop = Arc::clone(&stop);
        std::thread::Builder::new()
            .name("clipboard-x11".into())
            .spawn(move || {
                let result = nanopdf_engine::guard(|| match Server::new(data) {
                    Ok(mut server) => {
                        // Do not announce success until ownership has been confirmed by X11.
                        if tx.send(Ok(())).is_ok() {
                            server.serve(&worker_stop)?;
                        }
                        Ok::<(), String>(())
                    }
                    Err(error) => {
                        let _ = tx.send(Err(error));
                        Ok(())
                    }
                });
                match result {
                    Ok(Ok(())) => {}
                    Ok(Err(error)) => log::warn!("X11 clipboard owner stopped: {error}"),
                    Err(error) => log::warn!("X11 clipboard owner failed: {error}"),
                }
            })
            .map_err(|error| error.to_string())?;
        let owner = Self { stop };
        rx.recv_timeout(Duration::from_secs(3)).map_err(|error| format!("X11 clipboard owner did not start: {error}"))??;
        Ok(owner)
    }
}

struct Transfer {
    bytes: Arc<[u8]>,
    target: Atom,
    offset: usize,
    touched: Instant,
}

struct Server {
    connection: RustConnection,
    clipboard: Atom,
    targets: Atom,
    incr: Atom,
    data: HashMap<Atom, Arc<[u8]>>,
    transfers: HashMap<(Window, Atom), Transfer>,
    chunk: usize,
}

fn message(error: impl std::fmt::Display) -> String {
    error.to_string()
}

impl Server {
    fn new(data: Bundle) -> Result<Self, String> {
        let (connection, screen) = x11rb::connect(None).map_err(message)?;
        let root = connection.setup().roots.get(screen).ok_or("X11 screen is missing")?.root;
        let window = connection.generate_id().map_err(message)?;
        connection
            .create_window(
                x11rb::COPY_DEPTH_FROM_PARENT,
                window,
                root,
                0,
                0,
                1,
                1,
                0,
                xproto::WindowClass::INPUT_OUTPUT,
                0,
                &xproto::CreateWindowAux::new(),
            )
            .map_err(message)?
            .check()
            .map_err(message)?;
        let atom = |name: &str| -> Result<Atom, String> {
            Ok(connection.intern_atom(false, name.as_bytes()).map_err(message)?.reply().map_err(message)?.atom)
        };
        let clipboard = atom("CLIPBOARD")?;
        let targets = atom("TARGETS")?;
        let incr = atom("INCR")?;
        let mut values = HashMap::new();
        for (name, bytes) in data {
            values.insert(atom(name)?, bytes);
        }
        // Maximum-request length includes the ChangeProperty header and padding.
        let chunk = connection.maximum_request_bytes().saturating_sub(64).min(64 * 1024);
        if chunk == 0 {
            return Err("X11 cannot transfer clipboard properties".into());
        }
        connection.set_selection_owner(window, clipboard, x11rb::CURRENT_TIME).map_err(message)?.check().map_err(message)?;
        if connection.get_selection_owner(clipboard).map_err(message)?.reply().map_err(message)?.owner != window {
            return Err("X11 rejected clipboard ownership".into());
        }
        Ok(Self { connection, clipboard, targets, incr, data: values, transfers: HashMap::new(), chunk })
    }

    fn serve(&mut self, stop: &AtomicBool) -> Result<(), String> {
        while !stop.load(Ordering::Acquire) {
            self.transfers.retain(|_, transfer| transfer.touched.elapsed() < TRANSFER_TIMEOUT);
            // Poll rather than block: dropping the application owner closes its X11
            // connection even if no paste request or SelectionClear arrives.
            match self.connection.poll_for_event().map_err(message)? {
                Some(Event::SelectionRequest(request)) if request.selection == self.clipboard => {
                    if let Err(error) = self.request(request) {
                        log::debug!("X11 paste request failed: {error}");
                    }
                }
                Some(Event::PropertyNotify(event)) if event.state == Property::DELETE => {
                    if let Err(error) = self.advance(event.window, event.atom) {
                        self.transfers.remove(&(event.window, event.atom));
                        log::debug!("X11 clipboard transfer failed: {error}");
                    }
                }
                Some(Event::DestroyNotify(event)) => self.transfers.retain(|(window, _), _| *window != event.window),
                Some(Event::SelectionClear(event)) if event.selection == self.clipboard => return Ok(()),
                Some(_) => {}
                None => std::thread::sleep(Duration::from_millis(5)),
            }
        }
        Ok(())
    }

    fn request(&mut self, request: SelectionRequestEvent) -> Result<(), String> {
        // ICCCM clients may pass None as property, in which case target is used.
        let property = if request.property == x11rb::NONE { request.target } else { request.property };
        let result = self.convert(&request, property);
        let notify = SelectionNotifyEvent {
            response_type: xproto::SELECTION_NOTIFY_EVENT,
            sequence: 0,
            time: request.time,
            requestor: request.requestor,
            selection: request.selection,
            target: request.target,
            property: if result.is_ok() { property } else { x11rb::NONE },
        };
        self.connection.send_event(false, request.requestor, EventMask::NO_EVENT, notify).map_err(message)?.check().map_err(message)?;
        self.connection.flush().map_err(message)?;
        result
    }

    fn convert(&mut self, request: &SelectionRequestEvent, property: Atom) -> Result<(), String> {
        if request.target == self.targets {
            let mut targets: Vec<_> = self.data.keys().copied().collect();
            targets.push(self.targets);
            self.connection
                .change_property32(PropMode::REPLACE, request.requestor, property, AtomEnum::ATOM, &targets)
                .map_err(message)?
                .check()
                .map_err(message)?;
            return Ok(());
        }
        let bytes = self.data.get(&request.target).ok_or("unsupported clipboard target")?;
        if bytes.len() <= self.chunk {
            self.connection
                .change_property8(PropMode::REPLACE, request.requestor, property, request.target, bytes)
                .map_err(message)?
                .check()
                .map_err(message)?;
        } else {
            if self.transfers.len() >= MAX_TRANSFERS || self.transfers.contains_key(&(request.requestor, property)) {
                return Err("too many simultaneous clipboard transfers".into());
            }
            let length = u32::try_from(bytes.len()).map_err(message)?;
            self.connection
                .change_window_attributes(
                    request.requestor,
                    &xproto::ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE | EventMask::STRUCTURE_NOTIFY),
                )
                .map_err(message)?
                .check()
                .map_err(message)?;
            self.connection
                .change_property32(PropMode::REPLACE, request.requestor, property, self.incr, &[length])
                .map_err(message)?
                .check()
                .map_err(message)?;
            self.transfers.insert(
                (request.requestor, property),
                Transfer { bytes: Arc::clone(bytes), target: request.target, offset: 0, touched: Instant::now() },
            );
        }
        Ok(())
    }

    fn advance(&mut self, window: Window, property: Atom) -> Result<(), String> {
        let Some(transfer) = self.transfers.get_mut(&(window, property)) else { return Ok(()) };
        let end = transfer.offset.saturating_add(self.chunk).min(transfer.bytes.len());
        let bytes = transfer.bytes.get(transfer.offset..end).ok_or("invalid clipboard transfer offset")?;
        self.connection.change_property8(PropMode::REPLACE, window, property, transfer.target, bytes).map_err(message)?.check().map_err(message)?;
        self.connection.flush().map_err(message)?;
        if bytes.is_empty() {
            self.transfers.remove(&(window, property));
        } else {
            transfer.offset = end;
            transfer.touched = Instant::now();
        }
        Ok(())
    }
}
