//! Owner of the active seat0 session, from systemd-logind (or elogind) over the system bus:
//! `Seat.ActiveSession` → `Session.User`, and `Session.LockedHint` (a locked session counts as inactive, so a lock
//! screen password never reaches the agent). keyloom-inputd re-reads it on every logind `PropertiesChanged` signal (no
//! polling); the agent asks once per refused connection, to tell "not my turn" from "inputd won't take me".

use zbus::MatchRule;
use zbus::blocking::{Connection, MessageIterator, Proxy, proxy::Builder};
use zbus::message::Type;
use zbus::proxy::CacheProperties;
use zbus::zvariant::OwnedObjectPath;

const LOGIN1: &str = "org.freedesktop.login1";
const SEAT0: &str = "/org/freedesktop/login1/seat/seat0";

fn proxy<'a>(
    conn: &Connection,
    path: OwnedObjectPath,
    interface: &'a str,
) -> zbus::Result<Proxy<'a>> {
    Builder::new(conn)
        .destination(LOGIN1)?
        .path(path)?
        .interface(interface)?
        .cache_properties(CacheProperties::No)
        .build()
}

/// The uid owning the active, unlocked session on seat0, None for the greeter, a locked screen or no session.
pub fn active_uid(conn: &Connection) -> zbus::Result<Option<u32>> {
    let seat = proxy(
        conn,
        OwnedObjectPath::try_from(SEAT0)?,
        "org.freedesktop.login1.Seat",
    )?;
    let (id, path): (String, OwnedObjectPath) = seat.get_property("ActiveSession")?;
    if id.is_empty() {
        return Ok(None);
    }
    let session = proxy(conn, path, "org.freedesktop.login1.Session")?;
    let (uid, _): (u32, OwnedObjectPath) = session.get_property("User")?;
    let locked: bool = session.get_property("LockedHint").unwrap_or(false);
    Ok((!locked).then_some(uid))
}

/// Calls `on_change` with the current owner, then after every logind property change. Returns on a bus error.
pub fn watch(mut on_change: impl FnMut(Option<u32>)) -> zbus::Result<()> {
    let conn = Connection::system()?;
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender(LOGIN1)?
        .interface("org.freedesktop.DBus.Properties")?
        .member("PropertiesChanged")?
        .build();
    // Subscribe before the first read, so no change slips in between.
    let signals = MessageIterator::for_match_rule(rule, &conn, Some(64))?;
    on_change(active_uid(&conn)?);
    for message in signals {
        message?;
        on_change(active_uid(&conn)?);
    }
    Ok(())
}
