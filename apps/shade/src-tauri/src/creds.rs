//! Device passwords in the OS credential store: Windows Credential Manager, or Secret Service
//! on Linux. Entries are `service = "DeskShade"`, `user = "rustdesk:<id>"`.

const SERVICE: &str = "DeskShade";

fn entry(id: &str) -> Result<keyring::Entry, String> {
    keyring::Entry::new(SERVICE, &format!("rustdesk:{id}")).map_err(|e| e.to_string())
}

pub fn get(id: &str) -> Option<String> {
    entry(id).ok()?.get_password().ok().filter(|p| !p.is_empty())
}

pub fn has(id: &str) -> bool {
    get(id).is_some()
}

pub fn set(id: &str, password: &str) -> Result<(), String> {
    if password.is_empty() {
        return clear(id);
    }
    entry(id)?.set_password(password).map_err(|e| e.to_string())
}

pub fn clear(id: &str) -> Result<(), String> {
    match entry(id)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}
