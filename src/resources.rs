use sha2::{Digest, Sha256};

pub(crate) static DEFAULT_PROFILE: &str = include_str!("../data/default-profile.json");
pub(crate) static LANDMARKS: &str = include_str!("../data/landmarks.tsv");
pub(crate) static TERRAIN_ANCHORS: &str = include_str!("../data/terrain-anchors.tsv");

pub fn verify() -> std::io::Result<()> {
    for (name, bytes, expected) in [
        (
            "Geologica.ttf",
            crate::GEOLOGICA,
            "9124d9e88ac6c11d761f35241713a51d68e2c4ebedce0edaca834717a00959ec",
        ),
        (
            "radar-icons.png",
            crate::atlas::BUNDLED_ATLAS,
            "2a24d3b35c72e6637fbc424bbdc70a14c25143208b45e7c60b3fa2042f5624df",
        ),
        (
            "truesightofexile.png",
            crate::branding::HEADER_LOGO,
            "904598d1b5457184f7161ede7f76be731ea9df08d9bf21a8e9e3399702600c2d",
        ),
    ] {
        verify_digest(name, bytes, expected)?;
    }
    for (name, text, expected) in [
        (
            "default-profile.json",
            DEFAULT_PROFILE,
            "3b59a5cb40dfb5bb77c04c4306c513725b52ce21edd37fbe78ce8807eab5578c",
        ),
        (
            "landmarks.tsv",
            LANDMARKS,
            "6ab741a76017f1dafd1406a4e07cd91b0cda647e88830cc62a8df6f6afe6442b",
        ),
        (
            "terrain-anchors.tsv",
            TERRAIN_ANCHORS,
            "acc8d61790422d30cad12ca7f7a362b7d5335dea0196b6f085955ccb0f5c597a",
        ),
    ] {
        verify_digest(name, text.replace("\r\n", "\n").as_bytes(), expected)?;
    }
    if crate::branding::app_icon(true).is_null() {
        return Err(std::io::Error::other(
            "Embedded Windows icon is missing or invalid",
        ));
    }
    Ok(())
}

fn verify_digest(name: &str, bytes: &[u8], expected: &str) -> std::io::Result<()> {
    if hex::encode(Sha256::digest(bytes)) == expected {
        Ok(())
    } else {
        Err(std::io::Error::other(format!(
            "Embedded resource failed integrity check: {name}"
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_resources_pass_integrity_check() {
        verify().unwrap();
    }

    #[test]
    fn changed_resource_is_rejected() {
        assert!(
            verify_digest(
                "test",
                b"changed",
                &hex::encode(Sha256::digest(b"original"))
            )
            .is_err()
        );
    }
}
