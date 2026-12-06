use anyhow::{Context, Result, ensure};
use crust_core::authenticator::{Account, Authenticator};
use tokio::sync::oneshot;

use crate::files::https_url;

const APP_ID: &str = "DREAMSBORNE_MSA_CLIENT_ID";
const KEYRING_SERVICE: &str = "Dreamsborne SMP Launcher";

pub struct DeviceCode {
    pub code: String,
    pub url: String,
}

pub fn has_client_id() -> bool {
    client_id().is_some()
}

fn client_id() -> Option<String> {
    option_env!("DREAMSBORNE_MSA_CLIENT_ID")
        .map(str::to_owned)
        .filter(|id| !id.trim().is_empty())
        .or_else(|| {
            std::env::var(APP_ID)
                .ok()
                .filter(|id| !id.trim().is_empty())
        })
}

fn entry(id: &str) -> Result<keyring::Entry> {
    Ok(keyring::Entry::new(KEYRING_SERVICE, id)?)
}

pub fn restore() -> Result<Option<Account>> {
    let Some(id) = client_id() else {
        return Ok(None);
    };
    let entry = entry(&id)?;
    let token = match entry.get_password() {
        Ok(token) => token,
        Err(keyring::Error::NoEntry) => return Ok(None),
        Err(error) => {
            return Err(error)
                .context("No se pudo leer la sesión guardada en el almacén de credenciales");
        }
    };
    let auth = Authenticator::with_client_id(id)?;
    let account = crate::game::runtime()?
        .block_on(async {
            let session = auth.microsoft().refresh(&token).await?;
            auth.complete(session).await
        })
        .map_err(|_| {
            anyhow::anyhow!("La sesión guardada expiró o no se pudo renovar. Inicia sesión de nuevo")
        })?;
    save(&entry, &account)?;
    Ok(Some(account))
}

pub fn sign_in(
    on_code: impl FnOnce(DeviceCode),
    cancel: oneshot::Receiver<()>,
) -> Result<Option<Account>> {
    let id = client_id()
        .context("Falta configurar DREAMSBORNE_MSA_CLIENT_ID (ID de aplicación de Microsoft Entra)")?;
    let entry = entry(&id)?;
    let auth = Authenticator::with_client_id(id)?;
    crate::game::runtime()?.block_on(async {
        tokio::select! {
            _ = cancel => Ok(None),
            result = async {
                let flow = auth.device_code().await.map_err(|_| {
                    anyhow::anyhow!("Microsoft no pudo iniciar el código de dispositivo. Verifica el Client ID y los flujos de cliente público")
                })?;
                let base = https_url(flow.verification_uri())?;
                let url = https_url(&flow.verification_uri_complete())?;
                ensure!(
                    [base.host_str(), url.host_str()].into_iter().all(|host| matches!(
                        host,
                        Some(
                            "www.microsoft.com"
                                | "microsoft.com"
                                | "login.microsoftonline.com"
                                | "microsoftonline.com"
                        )
                    )),
                    "Microsoft devolvió una página de acceso inesperada"
                );
                let url = url.to_string();
                on_code(DeviceCode {
                    code: flow.user_code().to_owned(),
                    url: url.clone(),
                });
                let _ = open::that_detached(&url);
                let account = flow.wait().await.map_err(|err| {
                    let detail = err.to_string();
                    if detail.contains("403") {
                        anyhow::anyhow!(
                            "Microsoft rechazó el registro de aplicación (HTTP 403). Verifica que el Client ID esté aprobado por Mojang (aka.ms/mce-reviewappid)"
                        )
                    } else {
                        anyhow::anyhow!(
                            "Se canceló el acceso o Microsoft no pudo verificar tu licencia de Minecraft: Java Edition"
                        )
                    }
                })?;
                save(&entry, &account)?;
                Ok(Some(account))
            } => result,
        }
    })
}

pub fn renew(account: &Account, runtime: &tokio::runtime::Runtime) -> Result<Account> {
    let id = client_id().context("Falta configurar el ID de aplicación de Microsoft")?;
    let entry = entry(&id)?;
    let auth = Authenticator::with_client_id(id)?;
    let renewed = runtime.block_on(auth.refresh(account)).map_err(|_| {
        anyhow::anyhow!(
            "Minecraft no pudo renovar tu sesión. Vuelve a iniciar sesión con Microsoft"
        )
    })?;
    save(&entry, &renewed)?;
    Ok(renewed)
}

pub fn sign_out() -> Result<()> {
    let Some(id) = client_id() else { return Ok(()) };
    match entry(&id)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(error) => {
            Err(error).context("No se pudo borrar la sesión del almacén de credenciales")
        }
    }
}

fn save(entry: &keyring::Entry, account: &Account) -> Result<()> {
    ensure!(
        !account.meta.demo && !account.uuid.is_empty(),
        "Se requiere una cuenta de Microsoft que posea Minecraft: Java Edition"
    );
    let token = account
        .refresh_token
        .as_deref()
        .context("Microsoft no devolvió un token de renovación")?;
    entry
        .set_password(token)
        .context("No se pudo guardar la sesión en el almacén de credenciales del sistema")?;
    Ok(())
}
