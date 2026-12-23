/// What this computer calls itself on the network, as a name the phone accepts.
pub fn computer_name() -> String {
    clean(&os_name().unwrap_or_default())
}

fn clean(name: &str) -> String {
    let name: String = name.chars().filter(|c| !c.is_control()).collect();
    let name = name.trim();
    let ends = name.char_indices().map(|(at, c)| at + c.len_utf8());
    match ends.take_while(|end| *end <= 200).last() {
        Some(end) => name[..end].into(),
        None => "My computer".into(),
    }
}

#[cfg(unix)]
fn os_name() -> Option<String> {
    let mut name = [0u8; 256];
    // SAFETY: the buffer is writable for the length given, one less than it has, so it stays zero-terminated
    let got = unsafe { libc::gethostname(name.as_mut_ptr().cast(), name.len() - 1) };
    let end = name.iter().position(|b| *b == 0)?;
    (got == 0).then(|| String::from_utf8_lossy(&name[..end]).into_owned())
}

#[cfg(windows)]
fn os_name() -> Option<String> {
    std::env::var("COMPUTERNAME").ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync::routes::is_name;

    #[test]
    fn a_name_the_phone_accepts() {
        assert!(is_name(&computer_name()));
        assert_eq!(clean(" my-\npc "), "my-pc");
        assert_eq!(clean("\t"), "My computer");
        let long = clean(&"é".repeat(150));
        assert!(is_name(&long) && long.len() == 200);
    }
}
