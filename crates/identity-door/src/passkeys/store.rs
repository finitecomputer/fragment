//! The passkey door's state (passkeys.rs): its accounts, each with its
//! passkeys and the flows they answered lately, and its open invites'
//! hashes; and, in files of their own, the accounts the home's owner
//! removed and the invites made since the home had its owner.
//! JSON files, owner-only, in their own directory (a box's encrypted
//! disk). Every change is a read, a change and an atomic replace under an
//! exclusive lock, so the running door and its `invite` command, two
//! processes, never lose each other's writes; a read takes the lock shared.
//! Nothing secret is in it: a passkey is a public key, an invite is kept
//! as its SHA-256 alone.

use std::fs::{self, File, OpenOptions};
use std::io::Write as _;
use std::os::unix::fs::{DirBuilderExt as _, MetadataExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use webauthn_rs::prelude::{Passkey, Uuid};

use super::backup::Backup;

/// Accounts one door holds, at most (a home's people): those here and
/// those removed, together.
pub const ACCOUNTS_MAX: usize = 1000;
/// Passkeys one account holds, at most.
pub const PASSKEYS_MAX: usize = 16;
/// Flows one account answered, remembered at once (each until its token
/// could no longer open, passkeys.rs `FLOW_TTL_S`): a person signs in a
/// few times in five minutes. Past it, that account's next sign-in waits,
/// and no one else's.
pub const SPENT_MAX: usize = 32;
/// Open invites, at most.
pub const INVITES_MAX: usize = 100;
/// The state file, at most: room for `ACCOUNTS_MAX` accounts each at its
/// worst, some 34 MB (passkeys.rs `the_file_holds_every_account_at_its_worst`
/// measures it), so no account fills it for another. A home's real file is
/// kilobytes.
pub const FILE_BYTES_MAX: u64 = 40 << 20;
/// An account's email, at most.
pub const EMAIL_BYTES_MAX: usize = 254;

const FILE: &str = "accounts.json";
/// The accounts the home's owner removed, each whole, beside the others
/// in a file of its own: so the accounts' file stays as the door before
/// removals reads it (to that door, someone removed is simply gone), and
/// a rollback still starts. Bounded as the accounts' is.
const LEFT: &str = "left.json";
const LOCK: &str = "accounts.lock";
/// The asks an inviter's signatures answered (passkeys.rs `asked_invite`),
/// each event's id and when, in a file of its own beside the accounts, so
/// a replay is refused across this door's restarts too.
const ASKS: &str = "asks.json";
/// The asks' file at most (`passkeys::ASKS_MAX` asks are some 20 KB).
const ASKS_BYTES_MAX: u64 = 64 << 10;
/// The open invites made since the home had its owner (`Invite::owned`),
/// beside the accounts in a file of their own. Bounded as the accounts'
/// is (`INVITES_MAX` invites are some 40 KB).
const OWNED: &str = "invites-owned.json";

/// Whether an id is answered here for the first time.
#[derive(Debug, PartialEq, Eq)]
pub enum Ask {
    First,
    Again,
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("{path}: {source}")]
    Io { path: PathBuf, source: std::io::Error },
    #[error("{path}: readable or writable by others (mode {mode:o}): the door's state is its own")]
    Exposed { path: PathBuf, mode: u32 },
    #[error("{path}: past {FILE_BYTES_MAX} bytes")]
    TooLarge { path: PathBuf },
    #[error("{path}: not the door's state: {why}")]
    Malformed { path: PathBuf, why: String },
    #[error("{0}")]
    Full(&'static str),
    /// A value the door never writes (a state file changed by hand).
    #[error("{0}")]
    Invalid(&'static str),
}

/// One person: their passkeys, and the flows those answered lately.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Account {
    pub id: Uuid,
    pub email: String,
    pub created_at_s: i64,
    pub passkeys: Vec<Passkey>,
    /// The flows this account's passkeys answered, each kept until its
    /// token could no longer open (passkeys.rs `spend`), at most
    /// `SPENT_MAX`.
    pub spent: Vec<Spent>,
    /// The account's backup key (backup.rs): its public key alone. An
    /// account made before backup keys has none until one of its
    /// passkeys approves new words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backup: Option<Backup>,
}

/// A flow answered: its id, and when it began.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Spent {
    pub id: String,
    pub at_s: i64,
}

/// An invite to make one new account, for one email, until it expires.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Invite {
    /// SHA-256 (hex) of the invite's token (the link holds the token).
    pub token_sha256: String,
    pub email: String,
    pub expires_at_s: i64,
    /// Made once the home had its owner (passkeys.rs `owner`, its first
    /// account): the owner's, or the operator's command's. In a home with
    /// an owner only these open (`State::withdraw_unowned`). Every other
    /// was made before the home had one, or by a door from before owners.
    /// Not a field in a file: these are kept in a file of their own
    /// (`OWNED`), so the accounts' file stays as a door from before owners
    /// reads it, and a rollback past owners starts (to it, the owner's
    /// open invites are not there).
    #[serde(skip)]
    pub owned: bool,
}

#[derive(Serialize, Deserialize, Default, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct State {
    pub accounts: Vec<Account>,
    pub invites: Vec<Invite>,
    /// The accounts the home's owner removed, each whole (`LEFT`, its own
    /// file): none signs in, and the owner's invite brings one back, to
    /// its person's own passkeys and backup key. An id and an email are
    /// one account's across these and `accounts`.
    #[serde(skip)]
    pub left: Vec<Account>,
}

impl State {
    /// The account of `email` (case aside).
    pub fn by_email(&self, email: &str) -> Option<&Account> {
        self.accounts.iter().find(|a| a.email.eq_ignore_ascii_case(email))
    }

    pub fn by_email_mut(&mut self, email: &str) -> Option<&mut Account> {
        self.accounts.iter_mut().find(|a| a.email.eq_ignore_ascii_case(email))
    }

    pub fn by_id_mut(&mut self, id: Uuid) -> Option<&mut Account> {
        self.accounts.iter_mut().find(|a| a.id == id)
    }

    /// Whether any account holds a passkey of this credential id: a
    /// credential is one account's alone.
    pub fn credential_taken(&self, passkey: &Passkey) -> bool {
        self.accounts.iter().any(|a| a.passkeys.iter().any(|p| p.cred_id() == passkey.cred_id()))
    }

    /// Drops expired invites.
    pub fn prune(&mut self, now_s: i64) {
        self.invites.retain(|i| i.expires_at_s > now_s);
    }

    /// Once the home has its owner (its first account), drops every open
    /// invite made before it had one, or by a door from before owners
    /// (`Invite::owned`): from then on the owner alone invites. How many
    /// went. Every read applies it (`Store::load`), so none of those opens
    /// on any path, and the next change writes the file without them.
    pub fn withdraw_unowned(&mut self) -> usize {
        if self.accounts.is_empty() {
            return 0;
        }
        let before = self.invites.len();
        self.invites.retain(|i| i.owned);
        before - self.invites.len()
    }

    /// The state's own bounds, checked after every change.
    fn check(&self) -> Result<(), StoreError> {
        if self.accounts.len() + self.left.len() > ACCOUNTS_MAX {
            return Err(StoreError::Full("the door holds ACCOUNTS_MAX accounts, here and removed"));
        }
        if self.invites.len() > INVITES_MAX {
            return Err(StoreError::Full("the door holds INVITES_MAX open invites"));
        }
        let every: Vec<&Account> = self.accounts.iter().chain(&self.left).collect();
        for a in &every {
            if a.passkeys.len() > PASSKEYS_MAX {
                return Err(StoreError::Full("an account holds PASSKEYS_MAX passkeys"));
            }
            if a.spent.len() > SPENT_MAX {
                return Err(StoreError::Full("an account remembers SPENT_MAX flows"));
            }
            assert!(!a.email.is_empty() && a.email.len() <= EMAIL_BYTES_MAX, "an account's email is checked as it is made");
            if a.backup.as_ref().is_some_and(|b| b.key().is_none()) {
                return Err(StoreError::Invalid("an account's backup key is 32 bytes, in hex"));
            }
        }
        for (i, a) in every.iter().enumerate() {
            assert!(!every[..i].iter().any(|b| b.id == a.id || b.email.eq_ignore_ascii_case(&a.email)), "an account's id and email are its own");
        }
        Ok(())
    }
}

/// The open invites made since the home had its owner, as `OWNED` holds them.
fn owned_of(state: &State) -> Vec<Invite> {
    state.invites.iter().filter(|i| i.owned).cloned().collect()
}

/// The state's directory: made owner-only, refused when others may read it.
pub struct Store {
    dir: PathBuf,
}

fn io(path: &Path) -> impl FnOnce(std::io::Error) -> StoreError + '_ {
    move |source| StoreError::Io { path: path.to_path_buf(), source }
}

impl Store {
    pub fn open(dir: &Path) -> Result<Store, StoreError> {
        if !dir.exists() {
            fs::DirBuilder::new().recursive(true).mode(0o700).create(dir).map_err(io(dir))?;
        }
        let meta = fs::metadata(dir).map_err(io(dir))?;
        if meta.mode() & 0o077 != 0 {
            return Err(StoreError::Exposed { path: dir.to_path_buf(), mode: meta.mode() & 0o777 });
        }
        let s = Store { dir: dir.to_path_buf() };
        // a state that does not read stops the door at its start
        s.read()?;
        Ok(s)
    }

    fn lock(&self, exclusive: bool) -> Result<File, StoreError> {
        let path = self.dir.join(LOCK);
        let f = OpenOptions::new().create(true).truncate(false).write(true).mode(0o600).open(&path).map_err(io(&path))?;
        match exclusive {
            true => f.lock().map_err(io(&path))?,
            false => f.lock_shared().map_err(io(&path))?,
        }
        Ok(f)
    }

    /// The file `name`, parsed: its default when there is none yet.
    fn load_file<T: serde::de::DeserializeOwned + Default>(&self, name: &str, max: u64) -> Result<T, StoreError> {
        let path = self.dir.join(name);
        let meta = match fs::metadata(&path) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(T::default()),
            Err(e) => return Err(StoreError::Io { path, source: e }),
        };
        if meta.mode() & 0o077 != 0 {
            return Err(StoreError::Exposed { path, mode: meta.mode() & 0o777 });
        }
        if meta.len() > max {
            return Err(StoreError::TooLarge { path });
        }
        let bytes = fs::read(&path).map_err(io(&path))?;
        serde_json::from_slice(&bytes).map_err(|e| StoreError::Malformed { path, why: e.to_string() })
    }

    fn load(&self) -> Result<State, StoreError> {
        let mut state: State = self.load_file(FILE, FILE_BYTES_MAX)?;
        state.left = self.load_file(LEFT, FILE_BYTES_MAX)?;
        let owned: Vec<Invite> = self.load_file(OWNED, FILE_BYTES_MAX)?;
        state.invites.extend(owned.into_iter().map(|i| Invite { owned: true, ..i }));
        // someone in both files is here: a change cut short between its
        // two writes (`write`), or a rollback's door that made them an
        // account again. The accounts are the authority.
        let here = &state.accounts;
        state.left.retain(|l| !here.iter().any(|a| a.id == l.id || a.email.eq_ignore_ascii_case(&l.email)));
        // an invite is for an email with no account, here or removed: one
        // whose enrollment made its account, cut short before the owner's
        // invites' file was written (`write`), is spent
        let taken = |email: &str| state.accounts.iter().chain(&state.left).any(|a| a.email.eq_ignore_ascii_case(email));
        state.invites.retain(|i| !taken(&i.email));
        state.withdraw_unowned();
        state.check().map_err(|e| StoreError::Malformed { path: self.dir.join(FILE), why: e.to_string() })?;
        Ok(state)
    }

    /// The state as it is now.
    pub fn read(&self) -> Result<State, StoreError> {
        let _lock = self.lock(false)?;
        self.load()
    }

    /// Reads the state, applies `change`, and writes it back whole, all
    /// under the exclusive lock. When `change` refuses, nothing is written.
    pub fn change<T, E: From<StoreError>>(&self, change: impl FnOnce(&mut State) -> Result<T, E>) -> Result<T, E> {
        let _lock = self.lock(true)?;
        let mut state = self.load()?;
        let left: Vec<Uuid> = state.left.iter().map(|a| a.id).collect();
        let owned = owned_of(&state);
        let out = change(&mut state)?;
        state.check()?;
        self.write(&state, &left)?;
        if owned_of(&state) != owned {
            self.write_file(OWNED, &serde_json::to_vec(&owned_of(&state)).expect("invites serialize"), FILE_BYTES_MAX)?;
        }
        Ok(out)
    }

    /// The ask `id` at `now_s`: its first time, or again while it is
    /// remembered (`keep_s` from its first). At most `max` are remembered
    /// at once: past that, `Full`. Under the exclusive lock, written before
    /// it answers.
    pub fn asked(&self, id: &str, now_s: i64, keep_s: i64, max: usize) -> Result<Ask, StoreError> {
        let _lock = self.lock(true)?;
        let mut seen: Vec<(String, i64)> = self.load_file(ASKS, ASKS_BYTES_MAX)?;
        seen.retain(|(_, at)| now_s.saturating_sub(*at) <= keep_s);
        if seen.iter().any(|(a, _)| a == id) {
            return Ok(Ask::Again);
        }
        if seen.len() >= max {
            return Err(StoreError::Full("the door remembers ASKS_MAX asks at once"));
        }
        seen.push((id.to_string(), now_s));
        self.write_file(ASKS, &serde_json::to_vec(&seen).expect("ids serialize"), ASKS_BYTES_MAX)?;
        Ok(Ask::First)
    }

    /// `state` written, its removed accounts' file only when `left` (their
    /// ids before the change) moved. Someone moving between the two files
    /// is in the one they come to first, so a change cut short leaves them
    /// in both (read as here: `load`), never in neither. The owner's
    /// invites' file (`OWNED`) is written after, by `change`: an invite
    /// spent by an enrollment cut short between the two stays, its email
    /// with an account now, which no invite enrolls again.
    fn write(&self, state: &State, left: &[Uuid]) -> Result<(), StoreError> {
        // the accounts' file as the door before owners wrote it: its
        // invites are those made before the home had an owner
        #[derive(Serialize)]
        struct Accounts<'a> {
            accounts: &'a [Account],
            invites: Vec<&'a Invite>,
        }
        let file = Accounts { accounts: &state.accounts, invites: state.invites.iter().filter(|i| !i.owned).collect() };
        let accounts = || self.write_file(FILE, &serde_json::to_vec(&file).expect("the state serializes"), FILE_BYTES_MAX);
        let removed = || self.write_file(LEFT, &serde_json::to_vec(&state.left).expect("accounts serialize"), FILE_BYTES_MAX);
        let now: Vec<Uuid> = state.left.iter().map(|a| a.id).collect();
        if now == left {
            accounts()
        } else if now.iter().any(|id| !left.contains(id)) {
            removed().and_then(|()| accounts())
        } else {
            accounts().and_then(|()| removed())
        }
    }

    /// `bytes` as the file `name`, whole or not at all (a new file, synced,
    /// renamed over the old one).
    fn write_file(&self, name: &str, bytes: &[u8], max: u64) -> Result<(), StoreError> {
        let path = self.dir.join(name);
        let tmp = self.dir.join(format!("{name}.new"));
        let _ = fs::remove_file(&tmp);
        if bytes.len() as u64 > max {
            return Err(StoreError::TooLarge { path });
        }
        let mut f = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp).map_err(io(&tmp))?;
        f.write_all(bytes).and_then(|_| f.sync_all()).map_err(io(&tmp))?;
        fs::rename(&tmp, &path).map_err(io(&path))?;
        File::open(&self.dir).and_then(|d| d.sync_all()).map_err(io(&self.dir))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("door-store-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        d
    }

    fn account(email: &str) -> Account {
        Account { id: Uuid::new_v4(), email: email.into(), created_at_s: 1, passkeys: vec![], spent: vec![Spent { id: "a".repeat(64), at_s: 1 }], backup: None }
    }

    // Goal: an account's backup key is kept as the door wrote it, and read
    // back whole by a door opened again; an account with none is written
    // as before, without the field (so the door before backup keys, which
    // kept the field as it found it, reads this door's accounts).
    #[test]
    fn a_newer_doors_accounts_are_read_and_kept() {
        let d = dir("newer");
        let s = Store::open(&d).unwrap();
        s.change(|st| -> Result<(), StoreError> {
            st.accounts.push(account("ada@example.com"));
            Ok(())
        })
        .unwrap();
        let before = fs::read_to_string(d.join(FILE)).unwrap();
        assert!(!before.contains("backup"), "{before}");
        let backup = Backup { public_key: "ab".repeat(32), made_at_s: 7 };
        let newer = before.replacen("\"spent\"", &format!("\"backup\":{},\"spent\"", serde_json::to_string(&backup).unwrap()), 1);
        fs::write(d.join(FILE), &newer).unwrap();
        let again = Store::open(&d).unwrap();
        again
            .change(|st| -> Result<(), StoreError> {
                st.accounts.push(account("bo@example.com"));
                Ok(())
            })
            .unwrap();
        let st = again.read().unwrap();
        assert_eq!(st.by_email("ada@example.com").unwrap().backup.as_ref(), Some(&backup), "kept through a change");
        assert_eq!(st.by_email("bo@example.com").unwrap().backup, None);
        fs::remove_dir_all(&d).unwrap();
    }

    // Goal: a change is written whole and read back the same, by another
    // store on the same directory too (the `invite` command's); a refused
    // change writes nothing. Restart: a store opened again reads it all.
    #[test]
    fn changes_are_kept_whole() {
        let d = dir("kept");
        let s = Store::open(&d).unwrap();
        s.change(|st| -> Result<(), StoreError> {
            st.accounts.push(account("ada@example.com"));
            st.invites.push(Invite { token_sha256: "b".repeat(64), email: "bo@example.com".into(), expires_at_s: 100, owned: true });
            Ok(())
        })
        .unwrap();
        let other = Store::open(&d).unwrap();
        let st = other.read().unwrap();
        assert_eq!(st.accounts.len(), 1);
        assert!(st.by_email("ADA@example.com").is_some(), "an email's case is its own");
        assert_eq!(st.invites.len(), 1);
        let refused: Result<(), StoreError> = s.change(|st| {
            st.accounts.clear();
            Err(StoreError::Full("refused"))
        });
        assert!(refused.is_err());
        assert_eq!(Store::open(&d).unwrap().read().unwrap().accounts.len(), 1, "a refused change wrote nothing");
        assert_eq!(fs::metadata(d.join(FILE)).unwrap().mode() & 0o777, 0o600);
        fs::remove_dir_all(&d).unwrap();
    }

    // Goal: the bounds hold: past an account's passkeys or the invites'
    // number, a change is refused and nothing is written; a state others
    // may read, or one malformed, stops the store at its open.
    #[test]
    fn bounds_and_bad_states_are_refused() {
        let d = dir("bounds");
        let s = Store::open(&d).unwrap();
        let many: Result<(), StoreError> = s.change(|st| {
            for i in 0..=INVITES_MAX {
                st.invites.push(Invite { token_sha256: format!("{i:064}"), email: "x@example.com".into(), expires_at_s: 100, owned: false });
            }
            Ok(())
        });
        assert!(matches!(many, Err(StoreError::Full(_))));
        assert!(s.read().unwrap().invites.is_empty());
        fs::write(d.join(FILE), b"{\"accounts\":[],\"invites\":[],\"surprise\":1}").unwrap();
        fs::set_permissions(d.join(FILE), std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
        assert!(matches!(Store::open(&d), Err(StoreError::Malformed { .. })), "unknown fields refused");
        fs::write(d.join(FILE), b"{\"accounts\":[],\"invites\":[]}").unwrap();
        fs::set_permissions(d.join(FILE), std::os::unix::fs::PermissionsExt::from_mode(0o644)).unwrap();
        assert!(matches!(Store::open(&d), Err(StoreError::Exposed { .. })));
        fs::remove_dir_all(&d).unwrap();
    }

    // Goal: the accounts the owner removed are kept whole in a file of
    // their own, so the accounts' file stays as the door before removals
    // reads it (a rollback starts, and to it they are gone). Valid: moved
    // there and back, each read back by a store opened again. Invalid: a
    // change cut short between the two files leaves its person in both,
    // read as here, never in neither. Bound: here and removed together,
    // at most `ACCOUNTS_MAX`.
    #[test]
    fn those_removed_are_kept_beside_the_accounts() {
        let d = dir("left");
        let s = Store::open(&d).unwrap();
        let (ada, bo) = (account("ada@example.com"), account("bo@example.com"));
        s.change(|st| -> Result<(), StoreError> {
            st.accounts.extend([ada.clone(), bo.clone()]);
            Ok(())
        })
        .unwrap();
        let moved = |from_here: bool| {
            s.change(|st| -> Result<(), StoreError> {
                let (from, to) = if from_here { (&mut st.accounts, &mut st.left) } else { (&mut st.left, &mut st.accounts) };
                let i = from.iter().position(|a| a.id == bo.id).unwrap();
                to.push(from.remove(i));
                Ok(())
            })
            .unwrap()
        };
        moved(true);
        // the door before removals: its `State`, as it parses the file
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Before {
            accounts: Vec<Account>,
            #[allow(dead_code)]
            invites: Vec<Invite>,
        }
        let before: Before = serde_json::from_slice(&fs::read(d.join(FILE)).unwrap()).expect("the door before removals reads the accounts");
        assert_eq!(before.accounts.iter().map(|a| a.id).collect::<Vec<_>>(), [ada.id], "to it, bo is gone");
        let st = Store::open(&d).unwrap().read().unwrap();
        assert_eq!((st.accounts.len(), st.left.iter().map(|a| (a.id, a.spent.clone())).collect::<Vec<_>>()), (1, vec![(bo.id, bo.spent.clone())]), "kept whole, read back");
        assert_eq!(fs::metadata(d.join(LEFT)).unwrap().mode() & 0o777, 0o600);

        // brought back, cut short after its first write (the accounts'):
        // here, not in neither
        let removed_file = fs::read(d.join(LEFT)).unwrap();
        moved(false);
        fs::write(d.join(LEFT), &removed_file).unwrap();
        let st = Store::open(&d).unwrap().read().unwrap();
        assert!(st.by_email("bo@example.com").is_some() && st.left.is_empty(), "in both: here");
        // removed again: the next change writes both files whole
        moved(true);
        let st = Store::open(&d).unwrap().read().unwrap();
        assert_eq!((st.accounts.len(), st.left.len()), (1, 1));

        let full: Result<(), StoreError> = s.change(|st| {
            st.left.extend((0..ACCOUNTS_MAX - 1).map(|i| account(&format!("p{i}@example.com"))));
            Ok(())
        });
        assert!(matches!(full, Err(StoreError::Full(_))), "here and removed together, at most ACCOUNTS_MAX");
        assert_eq!(Store::open(&d).unwrap().read().unwrap().left.len(), 1, "nothing written");
        fs::remove_dir_all(&d).unwrap();
    }

    // Goal: expired invites go at a prune; open ones stay.
    #[test]
    fn expired_invites_are_pruned() {
        let mut st = State::default();
        st.invites.push(Invite { token_sha256: "a".repeat(64), email: "a@example.com".into(), expires_at_s: 10, owned: false });
        st.invites.push(Invite { token_sha256: "b".repeat(64), email: "b@example.com".into(), expires_at_s: 20, owned: false });
        st.prune(10);
        assert_eq!(st.invites.len(), 1);
        assert_eq!(st.invites[0].email, "b@example.com");
    }
}
