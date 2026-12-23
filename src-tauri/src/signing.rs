//! Signing with the system's own identities (Kition Desktop host actions `sign.identities` and
//! `sign.digest`; docs/kits.md): the macOS keychain (smart cards and tokens the system knows
//! included) and the Windows certificate store (`Cert:\CurrentUser\My`, smart cards included).
//! The host lists the identities that have a private key, with their certificates (public), and
//! signs a digest the kit computed, after the person confirmed it in Kition's own dialog. The
//! private key never leaves the store: the system signs with it, and only the signature comes back.
//!
//! On macOS the Security framework signs (`SecKeyCreateSignature`; RSA PKCS#1 v1.5 or ECDSA, DER
//! encoded); on Windows a PowerShell helper asks the store's key provider to sign (`SignHash`; RSA
//! PKCS#1 v1.5, or ECDSA as IEEE P1363 `r || s`). Elsewhere there are no identities.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde::Serialize;
use serde_json::{Value, json};
#[cfg(any(target_os = "macos", windows, test))]
use sha2::{Digest, Sha256};
use tauri::AppHandle;
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
use tokio::sync::oneshot;

use crate::request::Request;

type CommandResult<T = Value> = Result<T, String>;

/// One identity: its id (the SHA-256 of its certificate, hex), a name to show, its certificate
/// (DER, base64), and the certificates that issued it, as the system found them.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Identity {
    pub id: String,
    pub name: String,
    pub certificate: String,
    pub chain: Vec<String>,
}

/// A signature, its scheme (`rsa-pkcs1v15`, `ecdsa`), and how an ECDSA one is encoded (`der`, `p1363`).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Signature {
    pub signature: String,
    pub scheme: &'static str,
    pub encoding: &'static str,
}

/// The id of a certificate: its SHA-256, lowercase hex.
#[cfg(any(target_os = "macos", windows, test))]
pub fn certificate_id(der: &[u8]) -> String {
    hex::encode(Sha256::digest(der))
}

/// The digest's hash, and its length in bytes.
pub fn hash_length(hash: &str) -> Option<usize> {
    match hash {
        "sha256" => Some(32),
        "sha384" => Some(48),
        "sha512" => Some(64),
        _ => None,
    }
}

/// What the confirmation names: the identity, and the kit's purpose as plain text.
pub fn confirmation(identity: &str, purpose: &str) -> String {
    let purpose: String = purpose
        .chars()
        .filter(|c| !c.is_control())
        .take(200)
        .collect();
    let identity: String = identity
        .chars()
        .filter(|c| !c.is_control())
        .take(200)
        .collect();
    if purpose.trim().is_empty() {
        format!("A document asks to be signed with “{identity}”.")
    } else {
        format!("A document asks to be signed with “{identity}”:\n\n{purpose}")
    }
}

#[cfg(target_os = "macos")]
mod store {
    use security_framework::certificate::SecCertificate;
    use security_framework::identity::SecIdentity;
    use security_framework::item::{ItemClass, ItemSearchOptions, Limit, Reference, SearchResult};
    use security_framework::key::Algorithm;
    use security_framework::policy::SecPolicy;
    use security_framework::trust::SecTrust;

    use super::{BASE64, Engine, Identity, Signature, certificate_id};

    fn search(token: bool) -> Vec<SecIdentity> {
        let mut options = ItemSearchOptions::new();
        options
            .class(ItemClass::identity())
            .load_refs(true)
            .limit(Limit::All);
        if token {
            options.access_group_token();
        }
        options
            .search()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|found| match found {
                SearchResult::Ref(Reference::Identity(identity)) => Some(identity),
                _ => None,
            })
            .collect()
    }

    fn all() -> Vec<(SecIdentity, SecCertificate)> {
        let mut seen = std::collections::HashSet::new();
        search(false)
            .into_iter()
            .chain(search(true))
            .filter_map(|identity| {
                let certificate = identity.certificate().ok()?;
                seen.insert(certificate_id(&certificate.to_der()))
                    .then_some((identity, certificate))
            })
            .collect()
    }

    // `SecTrust::chain` needs the `macos-12` feature of security-framework, which is off.
    #[allow(deprecated)]
    fn chain(certificate: &SecCertificate) -> Vec<String> {
        let Ok(trust) = SecTrust::create_with_certificates(
            std::slice::from_ref(certificate),
            &[SecPolicy::create_x509()],
        ) else {
            return Vec::new();
        };
        // Evaluation builds the chain; whether it is trusted is the kit's to report.
        let _ = trust.evaluate_with_error();
        (1..trust.certificate_count())
            .filter_map(|index| trust.certificate_at_index(index))
            .map(|issuer| BASE64.encode(issuer.to_der()))
            .collect()
    }

    pub fn identities() -> Vec<Identity> {
        all()
            .into_iter()
            .map(|(_, certificate)| {
                let der = certificate.to_der();
                Identity {
                    id: certificate_id(&der),
                    name: certificate.subject_summary(),
                    chain: chain(&certificate),
                    certificate: BASE64.encode(der),
                }
            })
            .collect()
    }

    pub fn name_of(id: &str) -> Option<String> {
        all()
            .into_iter()
            .find(|(_, certificate)| certificate_id(&certificate.to_der()) == id)
            .map(|(_, certificate)| certificate.subject_summary())
    }

    pub fn sign(id: &str, digest: &[u8], hash: &str) -> Result<Signature, String> {
        let (identity, _) = all()
            .into_iter()
            .find(|(_, certificate)| certificate_id(&certificate.to_der()) == id)
            .ok_or_else(|| "this identity is not on this computer".to_owned())?;
        let key = identity
            .private_key()
            .map_err(|_| "the identity's key is not available".to_owned())?;
        // An elliptic-curve public key's external form is an uncompressed point (0x04 || X || Y).
        let ecdsa = key
            .public_key()
            .and_then(|public| public.external_representation())
            .is_some_and(|bytes| bytes.bytes().first() == Some(&0x04));
        let algorithm = match (ecdsa, hash) {
            (false, "sha256") => Algorithm::RSASignatureDigestPKCS1v15SHA256,
            (false, "sha384") => Algorithm::RSASignatureDigestPKCS1v15SHA384,
            (false, _) => Algorithm::RSASignatureDigestPKCS1v15SHA512,
            (true, "sha256") => Algorithm::ECDSASignatureDigestX962SHA256,
            (true, "sha384") => Algorithm::ECDSASignatureDigestX962SHA384,
            (true, _) => Algorithm::ECDSASignatureDigestX962SHA512,
        };
        let signature = key
            .create_signature(algorithm, digest)
            .map_err(|error| format!("the system did not sign: {}", error.description()))?;
        Ok(Signature {
            signature: BASE64.encode(signature),
            scheme: if ecdsa { "ecdsa" } else { "rsa-pkcs1v15" },
            encoding: "der",
        })
    }
}

#[cfg(windows)]
mod store {
    use serde_json::Value;

    use super::{BASE64, Engine, Identity, Signature};

    fn powershell(script: &str) -> Result<Value, String> {
        let output = std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", script])
            .output()
            .map_err(|_| "PowerShell is not available on this computer".to_owned())?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
        }
        let text = String::from_utf8_lossy(&output.stdout);
        if text.trim().is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_str(text.trim()).map_err(|error| error.to_string())
    }

    const LIST: &str = "Get-ChildItem Cert:\\CurrentUser\\My | Where-Object { $_.HasPrivateKey } | ForEach-Object { $chain = New-Object System.Security.Cryptography.X509Certificates.X509Chain; [void]$chain.Build($_); [pscustomobject]@{ Name = $_.GetNameInfo('SimpleName', $false); Raw = [Convert]::ToBase64String($_.RawData); Chain = @($chain.ChainElements | Select-Object -Skip 1 | ForEach-Object { [Convert]::ToBase64String($_.Certificate.RawData) }) } } | ConvertTo-Json -Compress -Depth 4";

    pub fn identities() -> Vec<Identity> {
        let listed = powershell(LIST).unwrap_or(Value::Null);
        let entries = match listed {
            Value::Array(entries) => entries,
            Value::Null => Vec::new(),
            one => vec![one],
        };
        entries
            .iter()
            .filter_map(|entry| {
                let raw = entry.get("Raw")?.as_str()?;
                let der = BASE64.decode(raw).ok()?;
                let chain = match entry.get("Chain") {
                    Some(Value::Array(chain)) => chain.clone(),
                    Some(Value::String(one)) => vec![Value::String(one.clone())],
                    _ => Vec::new(),
                };
                Some(Identity {
                    id: super::certificate_id(&der),
                    name: entry.get("Name")?.as_str()?.to_owned(),
                    certificate: raw.to_owned(),
                    chain: chain
                        .iter()
                        .filter_map(|issuer| issuer.as_str().map(str::to_owned))
                        .collect(),
                })
            })
            .collect()
    }

    pub fn name_of(id: &str) -> Option<String> {
        identities()
            .into_iter()
            .find(|identity| identity.id == id)
            .map(|identity| identity.name)
    }

    pub fn sign(id: &str, digest: &[u8], hash: &str) -> Result<Signature, String> {
        let identity = identities()
            .into_iter()
            .find(|identity| identity.id == id)
            .ok_or_else(|| "this identity is not on this computer".to_owned())?;
        let algorithm = match hash {
            "sha256" => "SHA256",
            "sha384" => "SHA384",
            _ => "SHA512",
        };
        // The certificate and the digest are base64 (no quotes reach the script); the store's key
        // provider signs, and the key stays in it.
        let script = format!(
            "$raw = [Convert]::FromBase64String('{}'); $digest = [Convert]::FromBase64String('{}'); $found = Get-ChildItem Cert:\\CurrentUser\\My | Where-Object {{ [Convert]::ToBase64String($_.RawData) -eq [Convert]::ToBase64String($raw) }} | Select-Object -First 1; $rsa = [System.Security.Cryptography.X509Certificates.RSACertificateExtensions]::GetRSAPrivateKey($found); if ($rsa) {{ $signature = $rsa.SignHash($digest, [System.Security.Cryptography.HashAlgorithmName]::{algorithm}, [System.Security.Cryptography.RSASignaturePadding]::Pkcs1); $scheme = 'rsa' }} else {{ $ec = [System.Security.Cryptography.X509Certificates.ECDsaCertificateExtensions]::GetECDsaPrivateKey($found); $signature = $ec.SignHash($digest); $scheme = 'ecdsa' }}; [pscustomobject]@{{ Signature = [Convert]::ToBase64String($signature); Scheme = $scheme }} | ConvertTo-Json -Compress",
            identity.certificate,
            BASE64.encode(digest),
        );
        let answer = powershell(&script)?;
        let signature = answer
            .get("Signature")
            .and_then(Value::as_str)
            .ok_or_else(|| "the system did not sign".to_owned())?
            .to_owned();
        let ecdsa = answer.get("Scheme").and_then(Value::as_str) == Some("ecdsa");
        Ok(Signature {
            signature,
            scheme: if ecdsa { "ecdsa" } else { "rsa-pkcs1v15" },
            encoding: if ecdsa { "p1363" } else { "der" },
        })
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod store {
    use super::{Identity, Signature};

    pub fn identities() -> Vec<Identity> {
        Vec::new()
    }

    pub fn name_of(_id: &str) -> Option<String> {
        None
    }

    pub fn sign(_id: &str, _digest: &[u8], _hash: &str) -> Result<Signature, String> {
        Err("this computer has no identity store Kition can sign with".into())
    }
}

/// `ListSigningIdentities`: the identities of the system's store that can sign.
#[tauri::command]
pub async fn list_signing_identities() -> CommandResult {
    let identities = tauri::async_runtime::spawn_blocking(store::identities)
        .await
        .map_err(|error| error.to_string())?;
    Ok(json!({ "identities": identities }))
}

/// Asks the person in Kition's own dialog whether to sign; the kit cannot answer it.
async fn confirm(app: &AppHandle, message: String) -> bool {
    let (sender, receiver) = oneshot::channel();
    app.dialog()
        .message(message)
        .title("Sign the document?")
        .kind(MessageDialogKind::Info)
        .buttons(MessageDialogButtons::OkCancelCustom(
            "Sign".into(),
            "Cancel".into(),
        ))
        .show(move |signed| {
            let _ = sender.send(signed);
        });
    receiver.await.unwrap_or(false)
}

/// `SignDigest`: signs `digest` (base64, the hash `hash` of what the kit signs) with the identity
/// `id`, once the person confirmed it. `null` when they declined.
#[tauri::command]
pub async fn sign_digest(app: AppHandle, request: Option<Value>) -> CommandResult {
    let request = Request::new(request);
    let id = request.str("id");
    let hash = request.str("hash");
    let length =
        hash_length(&hash).ok_or_else(|| "hash is sha256, sha384, or sha512".to_owned())?;
    let digest = BASE64
        .decode(request.str("digest"))
        .map_err(|_| "the digest is not base64".to_owned())?;
    if digest.len() != length {
        return Err(format!("a {hash} digest is {length} bytes"));
    }
    let lookup = id.clone();
    let name = tauri::async_runtime::spawn_blocking(move || store::name_of(&lookup))
        .await
        .map_err(|error| error.to_string())?
        .ok_or_else(|| "this identity is not on this computer".to_owned())?;
    if !confirm(&app, confirmation(&name, &request.str("purpose"))).await {
        return Ok(Value::Null);
    }
    let signature = tauri::async_runtime::spawn_blocking(move || store::sign(&id, &digest, &hash))
        .await
        .map_err(|error| error.to_string())??;
    Ok(json!(signature))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_hashes_and_the_confirmation() {
        assert_eq!(certificate_id(b"").len(), 64);
        assert_eq!(hash_length("sha256"), Some(32));
        assert_eq!(hash_length("md5"), None);
        let text = confirmation("Alice Example", "Approve\u{7}the contract");
        assert!(text.contains("“Alice Example”") && text.contains("Approvethe contract"));
        assert!(!confirmation("Alice", "").contains("\n"));
    }
}
