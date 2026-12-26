//! Who may connect (DESIGN.md "keyloom-inputd", client authentication), decided for every connection before any byte
//! is sent: the peer's **effective gid**, as `SO_PEERCRED` captured it at `connect()`, must be the `keyloom-agent`
//! group (only the installed, setgid `keyloom-agent` binary runs with it), and the peer's uid must own the active seat0
//! session.
//!
//! Why not `/proc/<pid>/exe`: reading another uid's `exe` link needs ptrace access (`CAP_SYS_PTRACE`), and a path check
//! can be bypassed by connecting first and exec'ing the real agent afterwards; the credentials of `connect()` can't.

use std::ffi::OsString;
use std::fmt;
use std::process::{Command, Stdio};

/// The group the installed agent is setgid to (`/usr/lib/sysusers.d/keyloom.conf`).
pub const AGENT_GROUP: &str = "keyloom-agent";
const GROUP_FILE: &str = "/etc/group";

/// Credentials of the connecting process (`SO_PEERCRED`): pid, uid and effective gid at `connect()`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Peer {
    pub pid: i32,
    pub uid: u32,
    pub gid: u32,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Rejection {
    /// The `keyloom-agent` group doesn't exist (broken install) and no development gid is set: nobody is accepted.
    NoAgentGroup,
    /// The peer's effective gid isn't the agent group: not the installed agent.
    NotTheAgent { gid: u32 },
    /// The uid doesn't own the active seat0 session (or it is locked).
    NotActiveSession(u32),
}

impl fmt::Display for Rejection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Rejection::NoAgentGroup => write!(f, "the {AGENT_GROUP} group doesn't exist"),
            Rejection::NotTheAgent { gid } => {
                write!(
                    f,
                    "effective gid {gid} is not the {AGENT_GROUP} group: not the Keyloom agent"
                )
            }
            Rejection::NotActiveSession(uid) => {
                write!(f, "uid {uid} doesn't own the active seat0 session")
            }
        }
    }
}

/// The gid of group `name` in `/etc/group`-format text. gid 0 is never accepted as the agent group (a misconfigured
/// entry must not admit root-group processes).
pub fn gid_in_group_file(text: &str, name: &str) -> Option<u32> {
    text.lines()
        .find_map(|line| {
            let mut f = line.split(':');
            (f.next()? == name)
                .then(|| f.nth(1)?.trim().parse::<u32>().ok())
                .flatten()
        })
        .filter(|&g| g != 0)
}

/// Resolves [`AGENT_GROUP`] by name, once at startup: `/etc/group` (where systemd-sysusers creates it), then
/// `getent group` for groups served by NSS only. None: the group doesn't exist.
pub fn agent_gid() -> Option<u32> {
    if let Some(g) = std::fs::read_to_string(GROUP_FILE)
        .ok()
        .and_then(|t| gid_in_group_file(&t, AGENT_GROUP))
    {
        return Some(g);
    }
    let out = Command::new("getent")
        .args(["group", AGENT_GROUP])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| gid_in_group_file(&String::from_utf8_lossy(&out.stdout), AGENT_GROUP))
        .flatten()
}

/// `KEYLOOM_DEV_AGENT_GID`, accepted by debug builds only (an agent run from a development tree, not setgid).
/// Release builds ignore the variable.
pub fn dev_agent_gid() -> Option<u32> {
    dev_gid_from(std::env::var_os("KEYLOOM_DEV_AGENT_GID"))
}

fn dev_gid_from(value: Option<OsString>) -> Option<u32> {
    value
        .filter(|_| cfg!(debug_assertions))
        .and_then(|v| v.to_str()?.trim().parse::<u32>().ok())
        .filter(|&g| g != 0)
}

/// The decision. `agent_gid` is [`agent_gid()`] resolved at startup; `active_uid` is the owner of the active, unlocked
/// seat0 session.
pub fn authenticate(
    peer: Peer,
    agent_gid: Option<u32>,
    dev_gid: Option<u32>,
    active_uid: Option<u32>,
) -> Result<(), Rejection> {
    if agent_gid.is_none() && dev_gid.is_none() {
        return Err(Rejection::NoAgentGroup);
    }
    if agent_gid != Some(peer.gid) && dev_gid != Some(peer.gid) {
        return Err(Rejection::NotTheAgent { gid: peer.gid });
    }
    if active_uid != Some(peer.uid) {
        return Err(Rejection::NotActiveSession(peer.uid));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const AGENT: u32 = 977;
    const PEER: Peer = Peer {
        pid: 42,
        uid: 1000,
        gid: AGENT,
    };

    fn with_gid(gid: u32) -> Peer {
        Peer { gid, ..PEER }
    }

    #[test]
    fn installed_agent_of_the_active_user_is_accepted() {
        assert_eq!(authenticate(PEER, Some(AGENT), None, Some(1000)), Ok(()));
    }

    #[test]
    fn other_effective_gids_are_refused() {
        // The user's own primary group, root's group, any other: not the setgid agent.
        for gid in [1000, 0, 100, AGENT + 1] {
            assert_eq!(
                authenticate(with_gid(gid), Some(AGENT), None, Some(1000)),
                Err(Rejection::NotTheAgent { gid })
            );
        }
    }

    #[test]
    fn a_missing_group_refuses_everyone() {
        assert_eq!(
            authenticate(PEER, None, None, Some(1000)),
            Err(Rejection::NoAgentGroup)
        );
    }

    #[test]
    fn only_the_active_session_owner_connects() {
        assert_eq!(
            authenticate(PEER, Some(AGENT), None, Some(1001)),
            Err(Rejection::NotActiveSession(1000))
        );
        assert_eq!(
            authenticate(PEER, Some(AGENT), None, None),
            Err(Rejection::NotActiveSession(1000))
        );
    }

    #[test]
    fn dev_gid_is_accepted_but_not_instead_of_the_session() {
        let dev = with_gid(1000);
        assert_eq!(authenticate(dev, None, Some(1000), Some(1000)), Ok(()));
        assert_eq!(
            authenticate(dev, Some(AGENT), Some(1000), Some(1000)),
            Ok(())
        );
        assert_eq!(
            authenticate(dev, None, Some(1000), Some(0)),
            Err(Rejection::NotActiveSession(1000))
        );
        assert_eq!(
            authenticate(dev, Some(AGENT), None, Some(1000)),
            Err(Rejection::NotTheAgent { gid: 1000 })
        );
    }

    #[test]
    fn dev_gid_is_debug_only_numeric_and_never_root() {
        assert_eq!(dev_gid_from(None), None);
        assert_eq!(dev_gid_from(Some("users".into())), None);
        assert_eq!(dev_gid_from(Some("0".into())), None);
        let expected = cfg!(debug_assertions).then_some(1000);
        assert_eq!(dev_gid_from(Some(" 1000\n".into())), expected);
    }

    #[test]
    fn group_file_parsing() {
        let text = "root:x:0:\ninput:x:104:keyloom\nkeyloom-agent:x:977:\nkeyloom-agent-old:x:5:\n";
        assert_eq!(gid_in_group_file(text, "keyloom-agent"), Some(977));
        assert_eq!(gid_in_group_file(text, "input"), Some(104));
        assert_eq!(gid_in_group_file(text, "keyloom"), None);
        assert_eq!(gid_in_group_file(text, "root"), None); // gid 0 never counts
        assert_eq!(
            gid_in_group_file("keyloom-agent:x:abc:\n", "keyloom-agent"),
            None
        );
        assert_eq!(
            gid_in_group_file("keyloom-agent:x\n", "keyloom-agent"),
            None
        );
        // getent prints the same format.
        assert_eq!(
            gid_in_group_file("keyloom-agent:*:61234:\n", "keyloom-agent"),
            Some(61234)
        );
    }
}
