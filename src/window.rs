use anyhow::{Result, bail, ensure};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use x11rb::{
    CURRENT_TIME, connection::Connection, protocol::xproto::*, rust_connection::RustConnection,
};

/// A uniquely titled X11 client window on the current display.
#[derive(Clone)]
pub struct Window {
    conn: Arc<RustConnection>,
    root: u32,
    id: u32,
    title: String,
}
fn atom(c: &RustConnection, name: &[u8]) -> Result<u32> {
    Ok(c.intern_atom(false, name)?.reply()?.atom)
}
impl Window {
    pub fn find(title: &str) -> Result<Self> {
        ensure!(!title.is_empty(), "empty window title");
        ensure!(
            std::env::var("XDG_SESSION_TYPE").as_deref() != Ok("wayland"),
            "window guards require X11"
        );
        let (c, screen) = x11rb::connect(None)?;
        let root = c.setup().roots[screen].root;
        let list = c
            .get_property(
                false,
                root,
                atom(&c, b"_NET_CLIENT_LIST")?,
                AtomEnum::WINDOW,
                0,
                u32::MAX,
            )?
            .reply()?;
        let windows = match list.value32() {
            Some(ids) => ids.collect(),
            None => c.query_tree(root)?.reply()?.children,
        };
        let name = atom(&c, b"_NET_WM_NAME")?;
        let mut found = None;
        for id in windows {
            for prop in [name, AtomEnum::WM_NAME.into()] {
                let Ok(reply) = c
                    .get_property(false, id, prop, AtomEnum::ANY, 0, 4096)?
                    .reply()
                else {
                    break;
                };
                if reply.value.is_empty() {
                    continue;
                }
                if reply.bytes_after == 0 && reply.value == title.as_bytes() {
                    ensure!(found.is_none(), "ambiguous window title: {title}");
                    found = Some(id);
                }
                break;
            }
        }
        let Some(id) = found else {
            bail!("window not found: {title}")
        };
        Ok(Self {
            conn: Arc::new(c),
            root,
            id,
            title: title.into(),
        })
    }
    pub fn title(&self) -> &str {
        &self.title
    }
    pub fn id(&self) -> u32 {
        self.id
    }
    pub fn focus(&self) -> Result<()> {
        let c = &self.conn;
        let active = atom(c, b"_NET_ACTIVE_WINDOW")?;
        let supported = c
            .get_property(
                false,
                self.root,
                atom(c, b"_NET_SUPPORTED")?,
                AtomEnum::ATOM,
                0,
                4096,
            )?
            .reply()?;
        if supported
            .value32()
            .is_some_and(|mut atoms| atoms.any(|a| a == active))
        {
            let event = ClientMessageEvent::new(32, self.id, active, [2, CURRENT_TIME, 0, 0, 0]);
            c.send_event(
                false,
                self.root,
                EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
                event,
            )?
            .check()?;
        } else {
            c.set_input_focus(InputFocus::PARENT, self.id, CURRENT_TIME)?
                .check()?;
        }
        Ok(())
    }
    pub fn is_focused(&self) -> Result<bool> {
        let mut id = self.conn.get_input_focus()?.reply()?.focus;
        while id > 1 && id != self.root {
            if id == self.id {
                return Ok(true);
            }
            id = self.conn.query_tree(id)?.reply()?.parent;
        }
        Ok(false)
    }
    pub fn wait_for_focus(&self) -> Result<()> {
        let start = Instant::now();
        while !self.is_focused()? {
            ensure!(
                start.elapsed() < Duration::from_secs(2),
                "focus timed out for {}",
                self.title
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    }
}
