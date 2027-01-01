use std::path::Path;

use crate::Git;

/// What Git says when a repository asks who you are. Anything else proves nothing.
const ASKS: [&str; 6] = [
    "could not read username",
    "terminal prompts disabled",
    "authentication failed",
    "repository not found",
    "returned error: 401",
    "returned error: 403",
];

/// Fails unless a stranger is turned away. It asks as nobody, so it works with every provider.
pub(crate) fn check(address: &str, folder: &Path, git: Git) -> Result<(), String> {
    let Some(web) = web_address(address) else {
        // A folder, for example on a drive at home. Who can read it is not for Git to say.
        return Ok(());
    };
    let nobody = ["-c", "credential.helper=", "-c", "core.askPass=", "ls-remote", &web];
    match git(folder, &nobody) {
        Ok(_) => Err(format!("{web} can be read by anyone. Make it private first")),
        Err(error) if ASKS.iter().any(|one| error.to_lowercase().contains(one)) => Ok(()),
        Err(error) => Err(format!("could not make sure that {web} is private: {error}")),
    }
}

/// The address a stranger would use. `None` for a folder.
fn web_address(address: &str) -> Option<String> {
    let host = |rest: &str| rest.rsplit_once('@').map_or(rest, |(_, host)| host).to_owned();
    if let Some((scheme, rest)) = address.split_once("://") {
        return match scheme {
            "file" => None,
            "ssh" | "git+ssh" => {
                let rest = host(rest);
                let (place, path) = rest.split_once('/')?;
                let place = place.split(':').next().unwrap_or(place);
                Some(format!("https://{place}/{path}"))
            }
            // Without the name and password that may stand in it.
            _ => Some(format!("{scheme}://{}", host(rest))),
        };
    }
    let (place, path) = address.split_once(':')?;
    // `C:\notes` is a folder, and `c:notes` a host with a short name.
    let drive = place.len() == 1 && path.starts_with(['/', '\\']);
    (!drive && !place.contains(['/', '\\'])).then(|| format!("https://{}/{path}", host(place)))
}

#[cfg(test)]
mod tests {
    use super::web_address;

    #[test]
    fn every_way_to_write_an_address_leads_to_the_one_a_stranger_uses() {
        for address in [
            "https://github.com/me/notes.git",
            "https://me:token@github.com/me/notes.git",
            "git@github.com:me/notes.git",
            "ssh://git@github.com:22/me/notes.git",
        ] {
            let web = web_address(address).unwrap();
            assert_eq!(web, "https://github.com/me/notes.git", "{address}");
        }
        assert_eq!(web_address("g:me/notes.git").unwrap(), "https://g/me/notes.git");
        for folder in ["C:\\notes", "D:/notes", "/mnt/nas/notes.git", "file:///mnt/notes"] {
            assert_eq!(web_address(folder), None, "{folder}");
        }
    }
}
