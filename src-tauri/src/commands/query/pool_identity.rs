use crate::models::ConnConfig;

pub(super) fn identity(
    config: &ConnConfig,
    password: Option<&str>,
    tunnel_password: &str,
) -> Result<[u8; 32], String> {
    use sha2::{Digest, Sha256};
    static SALT: std::sync::OnceLock<[u8; 16]> = std::sync::OnceLock::new();
    let serialized = serde_json::to_vec(config).map_err(|_| "无法核验连接配置")?;
    let mut hash = Sha256::new();
    hash.update(SALT.get_or_init(|| *uuid::Uuid::new_v4().as_bytes()));
    for bytes in [
        serialized.as_slice(),
        password.unwrap_or("").as_bytes(),
        tunnel_password.as_bytes(),
    ] {
        hash.update((bytes.len() as u64).to_le_bytes());
        hash.update(bytes);
    }
    Ok(hash.finalize().into())
}
