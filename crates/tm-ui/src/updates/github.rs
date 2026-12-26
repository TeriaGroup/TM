use reqwest::{
    StatusCode, Url,
    blocking::{Client, Response},
    header::{ACCEPT, LOCATION},
    redirect,
};
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    io::{self, Read, Write},
    time::Duration,
};
use tm_windows::i18n::fmt_tr;

const REPO: &str = "https://api.github.com/repos/TeriaGroup/TM";
const MAX_METADATA: u64 = 2 << 20;
const MAX_INSTALLER: u64 = 128 << 20;
pub(super) const VERSION: &str = env!("CARGO_PKG_VERSION");

fn bundled_token() -> Option<&'static str> {
    option_env!("TM_RELEASES_READ_TOKEN").filter(|value| !value.is_empty())
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}
#[derive(Deserialize)]
struct Asset {
    name: String,
    id: u64,
    size: u64,
    digest: Option<String>,
    state: String,
}

pub(super) struct Installer {
    pub version: Version,
    id: u64,
    size: u64,
    sha256: String,
}
pub(super) enum Latest {
    NoRelease,
    Current,
    New(Installer),
}
impl Installer {
    pub fn verify(&self, source: impl Read) -> io::Result<()> {
        verified_copy(source, &mut io::sink(), self)
    }
}

fn select(release: Release, current: &Version) -> Result<Latest, String> {
    if release.draft || release.prerelease {
        return Ok(Latest::NoRelease);
    }
    let tag = release
        .tag_name
        .strip_prefix('v')
        .unwrap_or(&release.tag_name);
    let version = Version::parse(tag).map_err(|_| "Тег релиза GitHub не содержит версию X.Y.Z.")?;
    if !version.pre.is_empty() {
        return Ok(Latest::NoRelease);
    }
    if version.cmp_precedence(current).is_le() {
        return Ok(Latest::Current);
    }
    let mut matching = release
        .assets
        .into_iter()
        .filter(|a| a.name == "TM-Setup.exe" && a.state == "uploaded");
    let asset = matching
        .next()
        .ok_or("В релиз ещё не добавлен TM-Setup.exe.")?;
    if matching.next().is_some() || asset.id == 0 || !(1..=MAX_INSTALLER).contains(&asset.size) {
        return Err("Некорректное вложение TM-Setup.exe в релизе GitHub.".into());
    }
    let hash = asset
        .digest
        .as_deref()
        .and_then(|d| d.strip_prefix("sha256:"))
        .filter(|d| d.len() == 64 && d.bytes().all(|b| b.is_ascii_hexdigit()))
        .ok_or("GitHub не предоставил SHA-256 установщика.")?;
    Ok(Latest::New(Installer {
        version,
        id: asset.id,
        size: asset.size,
        sha256: hash.to_ascii_lowercase(),
    }))
}

struct Access {
    primary: Option<String>,
    fallback: Option<&'static str>,
}
impl Access {
    fn new(
        personal: io::Result<Option<String>>,
        bundled: Option<&'static str>,
    ) -> Result<Self, String> {
        let personal = match personal {
            Ok(value) => value.filter(|s| !s.is_empty()),
            Err(_) if bundled.is_some() => None,
            Err(_) => return Err("Не удалось прочитать токен из учётных данных Windows.".into()),
        };
        let fallback = bundled.filter(|&token| personal.as_deref().is_some_and(|p| p != token));
        Ok(Self {
            primary: personal.or_else(|| bundled.map(str::to_owned)),
            fallback,
        })
    }
}

pub(super) struct Github {
    client: Client,
    repo: String,
    access: Access,
}
impl Github {
    pub fn new() -> Result<Self, String> {
        let client = Client::builder()
            .https_only(true)
            .redirect(redirect::Policy::none())
            .connect_timeout(Duration::from_secs(12))
            .timeout(Duration::from_secs(240))
            .user_agent(concat!("TM-TaskManager/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|_| "Не удалось настроить HTTPS.")?;
        Ok(Self {
            client,
            repo: REPO.into(),
            access: Access::new(super::credentials::read(), bundled_token())?,
        })
    }
    fn api(&self, path: &str, accept: &str, timeout: Duration) -> Result<Response, String> {
        let send = |token: Option<&str>| {
            let mut req = self
                .client
                .get(format!("{}{path}", self.repo))
                .header(ACCEPT, accept)
                .header("X-GitHub-Api-Version", "2022-11-28")
                .timeout(timeout);
            if let Some(token) = token {
                req = req.bearer_auth(token);
            }
            req.send()
                .map_err(|_| String::from("GitHub недоступен. Проверьте сеть и повторите попытку."))
        };
        let response = send(self.access.primary.as_deref())?;
        // GitHub also returns 404 for private assets that a credential cannot read.
        if let Some(token) = self.access.fallback
            && matches!(
                response.status(),
                StatusCode::UNAUTHORIZED
                    | StatusCode::FORBIDDEN
                    | StatusCode::NOT_FOUND
                    | StatusCode::TOO_MANY_REQUESTS
            )
        {
            return send(Some(token));
        }
        Ok(response)
    }
    pub fn latest(&self) -> Result<Latest, String> {
        let json = |path| self.api(path, "application/vnd.github+json", Duration::from_secs(20));
        let response = json("/releases/latest")?;
        if response.status() == StatusCode::NOT_FOUND {
            let list = json("/releases?per_page=1")?;
            if list.status().is_success() {
                return Ok(Latest::NoRelease);
            }
            return Err(status_error(list.status()));
        }
        if !response.status().is_success() {
            return Err(status_error(response.status()));
        }
        let mut buf = Vec::new();
        response
            .take(MAX_METADATA + 1)
            .read_to_end(&mut buf)
            .map_err(|_| "Не удалось прочитать описание релиза.")?;
        if buf.len() as u64 > MAX_METADATA {
            return Err("Описание релиза слишком велико.".into());
        }
        let release = serde_json::from_slice(&buf)
            .map_err(|_| "GitHub вернул некорректное описание релиза.")?;
        select(
            release,
            &Version::parse(VERSION).expect("Cargo package version"),
        )
    }
    pub fn download(&self, installer: &Installer, dest: &mut impl Write) -> Result<(), String> {
        let mut response = self.api(
            &format!("/releases/assets/{}", installer.id),
            "application/octet-stream",
            Duration::from_secs(240),
        )?;
        // GitHub can stream the asset directly or redirect to a signed CDN URL.
        for _ in 0..4 {
            if !response.status().is_redirection() {
                break;
            }
            let url = response
                .headers()
                .get(LOCATION)
                .and_then(|h| h.to_str().ok())
                .and_then(asset_url)
                .ok_or("GitHub вернул недопустимый адрес загрузки.")?;
            response = self
                .client
                .get(url)
                .send()
                .map_err(|_| "Не удалось скачать установщик с GitHub.")?;
        }
        if response.status() != StatusCode::OK {
            return Err(status_error(response.status()));
        }
        verified_copy(response, dest, installer)
            .map_err(|e| fmt_tr("Обновление не подготовлено: {0}", &[e.to_string()]))
    }
}
fn status_error(status: StatusCode) -> String {
    match status {
        StatusCode::UNAUTHORIZED | StatusCode::NOT_FOUND => fmt_tr(
            "Не удалось получить доступ к релизам TeriaGroup/TM (HTTP {0}).",
            &[status.to_string()],
        ),
        StatusCode::FORBIDDEN | StatusCode::TOO_MANY_REQUESTS => fmt_tr(
            "GitHub ограничил доступ (HTTP {0}). Повторите попытку позже.",
            &[status.to_string()],
        ),
        _ => fmt_tr(
            "GitHub вернул HTTP {0}. Повторите попытку позже.",
            &[status.to_string()],
        ),
    }
}
fn asset_url(address: &str) -> Option<Url> {
    let u = Url::parse(address).ok()?;
    (u.scheme() == "https"
        && u.username().is_empty()
        && u.password().is_none()
        && u.port().is_none()
        && matches!(
            u.host_str(),
            Some(
                "release-assets.githubusercontent.com"
                    | "objects.githubusercontent.com"
                    | "github.com"
            )
        ))
    .then_some(u)
}
fn verified_copy(input: impl Read, out: &mut impl Write, installer: &Installer) -> io::Result<()> {
    let mut input = input.take(installer.size + 1);
    let mut hash = Sha256::new();
    let mut total = 0;
    let mut buf = [0u8; 65536];
    loop {
        let n = input.read(&mut buf)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > installer.size {
            break;
        }
        hash.update(&buf[..n]);
        out.write_all(&buf[..n])?;
    }
    if total != installer.size || format!("{:x}", hash.finalize()) != installer.sha256 {
        return Err(io::Error::other(
            "размер или SHA-256 не совпадает с данными релиза GitHub.",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
