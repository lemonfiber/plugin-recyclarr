//! Recyclarr, told the preset each curator's quality profiles are held to by the
//! configuration it reads when it starts.
//!
//! The adapter rewrites `recyclarr.yml` in Recyclarr's configuration directory, which it
//! shares, through the kit's shared-directory helper: the section of the curator asked
//! about is pointed at it and its include named for the preset, and nothing else
//! changes. The curator's key goes into `secrets.yml` beside it, owner-only, named by
//! `!secret`. The first line of a `recyclarr.yml` the adapter writes carries the digest
//! of the rest, so one whose digest no longer holds, that is not the one the plugin
//! ships and not one the core wrote before this adapter did, is someone's own: it is
//! named in the refusal and never written over. The presets applied are kept beside it.
//! Recyclarr runs its sync at the times its schedule names and reads its configuration
//! when it starts, so a preset applied is in force on its next run, which a restart owes
//! it.

pub mod catalogue;
pub mod guidance;
pub mod include;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use async_trait::async_trait;
use lemonfiber_adapter_kit::shared::{Shared, SharedName, Unshared};
use lemonfiber_ports::media::preset::Preset;
use lemonfiber_ports::media::Kind;
use lemonfiber_ports::service::{
    Applied, Catalogued, Edited, Failure, Intended, Profiled, Reapplied, Syncing,
};
use sha2::{Digest as _, Sha256};

use self::catalogue::{resolved, Guide};
use self::guidance::{guidance, names, pointed, rewrite, section, INCLUDES};

/// What a failure names Recyclarr as.
const SERVICE: &str = "Recyclarr";

/// The file Recyclarr reads its configuration from.
pub const CONFIGURATION: &str = "recyclarr.yml";

/// The file Recyclarr reads every `!secret` from.
pub const SECRETS: &str = "secrets.yml";

/// The presets the adapter applied, by the media type of each curator.
pub const PRESETS: &str = "lemonfiber-presets.json";

/// The configuration the plugin ships.
const SHIPPED: &str = include_str!("../config/recyclarr/recyclarr.yml");

/// The configuration the core wrote, before this adapter did, from the file the
/// plugin shipped then.
const CORE_SHIPPED: &str = include_str!("recyclarr/lemonfiber-wrote.yml");

/// What the first line of a configuration the adapter wrote starts with, before the
/// digest of the rest.
const MARK: &str = "# lemonfiber wrote this; sha256 ";

/// The mode of `secrets.yml`, which carries every curator's key: Recyclarr's alone.
const SECRET: u32 = 0o600;

/// The mode of the files that carry nothing secret.
const READABLE: u32 = 0o644;

/// The longest key a curator is reached with.
const LONGEST_KEY: usize = 128;

/// The longest host a curator is reached on.
const LONGEST_HOST: usize = 253;

/// The largest configuration an edit carries, as the core reads one.
const LARGEST_EDIT: usize = 64 * 1024;

/// Where Recyclarr keeps its clone of the guides, beneath its configuration directory.
const GUIDES: [&str; 4] = ["resources", "trash-guides", "git", "official"];

/// The most bytes of guide files read for one curator, so guides grown without bound
/// are answered unreadable rather than held.
const LARGEST_GUIDES: usize = 32 * 1024 * 1024;

/// The most directories read beneath one place `metadata.json` names, so guides grown
/// without bound are answered unreadable rather than walked.
const MOST_GUIDE_DIRECTORIES: usize = 10_000;

/// The file in the guides naming where each kind of guide file sits.
const METADATA: &str = "metadata.json";

/// Where Recyclarr keeps what it last synced to each curator, beneath its configuration
/// directory.
const STATE: &str = "state";

/// The file Recyclarr writes each time a sync reaches a curator's quality profiles.
const PROFILES_SYNCED: &str = "quality-profile-mappings.json";

/// The directory every other configuration Recyclarr reads sits in.
const CONFIGS: &str = "configs";

/// Recyclarr's own settings file.
const SETTINGS: &str = "settings.yml";

/// The settings key that adds guides beside the official ones.
const PROVIDERS: &str = "resource_providers:";

/// The FNV-1a 64-bit offset basis and prime Recyclarr names a curator's state by.
const FNV: (u64, u64) = (0xcbf2_9ce4_8422_2325, 0x0100_0000_01b3);

/// Where each kind of guide file sits, as `metadata.json` names it for one curator.
#[derive(Debug, serde::Deserialize)]
struct JsonPaths {
    custom_formats: Vec<String>,
    quality_profiles: Vec<String>,
    custom_format_groups: Vec<String>,
}

/// What `metadata.json` holds.
#[derive(Debug, serde::Deserialize)]
struct Metadata {
    json_paths: BTreeMap<String, JsonPaths>,
}

/// What `recyclarr.yml` holds.
enum Held {
    /// A configuration the adapter may rewrite: the one it wrote, the shipped one, or
    /// one the core wrote.
    Ours(String),
    /// Someone's own, whole.
    Theirs(String),
}

/// One Recyclarr, told what to hold each curator to through its configuration
/// directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recyclarr {
    directory: PathBuf,
}

impl Recyclarr {
    /// The Recyclarr whose configuration directory is shared at `directory`.
    #[must_use]
    pub fn at(directory: &Path) -> Self {
        Self {
            directory: directory.to_path_buf(),
        }
    }

    /// Whether Recyclarr's configuration directory is there to write.
    pub async fn answers(&self) -> bool {
        tokio::fs::metadata(&self.directory)
            .await
            .is_ok_and(|held| held.is_dir())
    }

    /// What `file` holds, or none where it is not there.
    async fn read(&self, file: &str) -> Result<Option<String>, Failure> {
        Shared::at(&self.directory)
            .read(&SharedName::new(file).map_err(unshared)?)
            .await
            .map_err(unshared)?
            .map(|bytes| {
                String::from_utf8(bytes).map_err(|_| refused(&format!("{file} is not text")))
            })
            .transpose()
    }

    /// Write `contents` to `file` with `mode`, in one step.
    async fn put(&self, file: &str, contents: String, mode: u32) -> Result<(), Failure> {
        Shared::at(&self.directory)
            .write(
                &SharedName::new(file).map_err(unshared)?,
                contents.into_bytes(),
                mode,
            )
            .await
            .map_err(unshared)
    }

    /// What `recyclarr.yml` holds: the shipped file where there is none.
    async fn held(&self) -> Result<Held, Failure> {
        let Some(held) = self.read(CONFIGURATION).await? else {
            return Ok(Held::Ours(SHIPPED.to_owned()));
        };
        if let Some(rest) = ours(&held) {
            return Ok(Held::Ours(rest.to_owned()));
        }
        if held == SHIPPED || core_wrote(&held) {
            return Ok(Held::Ours(held));
        }
        Ok(Held::Theirs(held))
    }

    /// The configuration as the adapter may rewrite it; refused naming the file where it
    /// is someone's own.
    async fn configuration(&self) -> Result<String, Failure> {
        match self.held().await? {
            Held::Ours(configuration) => Ok(configuration),
            Held::Theirs(_) => Err(customised()),
        }
    }

    /// The presets last applied, or none where the file is not one the adapter can read,
    /// for writing over a hand edit.
    async fn presets_kept(&self) -> Result<BTreeMap<String, Preset>, Failure> {
        Ok(self
            .read(PRESETS)
            .await?
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default())
    }

    /// Write `profiled` over `base`, with every preset of `presets` kept, and answer the
    /// configuration written.
    async fn write(
        &self,
        base: &str,
        profiled: &Profiled,
        mut presets: BTreeMap<String, Preset>,
    ) -> Result<String, Failure> {
        let (written, named, key) = rewritten(base, profiled)?;
        presets.insert(profiled.which.media_type().to_owned(), profiled.preset);
        let secrets = self.secrets(&named, key).await?;
        self.put(SECRETS, secrets, SECRET).await?;
        self.put(
            PRESETS,
            serde_json::to_string(&presets).unwrap_or_default(),
            READABLE,
        )
        .await?;
        self.put(CONFIGURATION, written.clone(), READABLE).await?;
        Ok(written)
    }

    /// The presets last applied, by media type; refused as customised where the file is
    /// not one the adapter wrote.
    async fn presets(&self) -> Result<BTreeMap<String, Preset>, Failure> {
        self.read(PRESETS)
            .await?
            .map(|text| serde_json::from_str(&text).map_err(|_| customised()))
            .transpose()
            .map(Option::unwrap_or_default)
    }

    /// `secrets.yml` with the secret `name` holding `key`, every other line kept.
    async fn secrets(&self, name: &str, key: &str) -> Result<String, Failure> {
        let held = self.read(SECRETS).await?.unwrap_or_default();
        let mut out: Vec<&str> = held
            .lines()
            .filter(|line| {
                line.split_once(':')
                    .is_none_or(|(named, _)| named.trim() != name)
            })
            .collect();
        let ours = format!("{name}: \"{key}\"");
        out.push(&ours);
        Ok(out.join("\n") + "\n")
    }
}

impl Recyclarr {
    /// Every guide file of the kind each of `paths` holds, in it or in any directory
    /// beneath it as Recyclarr reads them, by where it is shown and what it holds; refused
    /// where one of `paths` holds more than `most` directories.
    async fn guide_files(
        root: &Shared,
        paths: &[String],
        held: &mut usize,
        most: usize,
    ) -> Result<Vec<(String, Vec<u8>)>, Unread> {
        let mut read = Vec::new();
        for path in paths {
            let top = beneath(
                root.clone(),
                path.split('/').filter(|step| !step.is_empty()),
            )?;
            let mut pending = vec![(top, path.clone())];
            let mut walked = 0;
            while let Some((directory, shown)) = pending.pop() {
                walked += 1;
                if walked > most {
                    return Err(Unread::Deep {
                        path: path.clone(),
                        most,
                    });
                }
                for name in directory.names().await? {
                    if !extended(&name, &["json"]) {
                        continue;
                    }
                    let bytes = directory.read(&name).await?.unwrap_or_default();
                    *held += bytes.len();
                    if *held > LARGEST_GUIDES {
                        return Err(Unread::Larger);
                    }
                    read.push((format!("{shown}/{}", name.as_str()), bytes));
                }
                let within = directory.directories().await?;
                for name in within.into_iter().rev() {
                    let shown = format!("{shown}/{}", name.as_str());
                    pending.push((directory.beneath(name), shown));
                }
            }
        }
        Ok(read)
    }

    /// Each of `files` read as `T`, refused naming the first that is not one.
    fn guides_as<T: serde::de::DeserializeOwned>(
        files: Vec<(String, Vec<u8>)>,
    ) -> Result<Vec<T>, Unread> {
        files
            .into_iter()
            .map(|(at, bytes)| {
                serde_json::from_slice(&bytes).map_err(|why| Unread::NotGuide {
                    at,
                    why: why.to_string(),
                })
            })
            .collect()
    }

    /// The guides Recyclarr syncs the curator of `which` from, as its clone holds them.
    async fn guide(&self, which: Kind) -> Result<Guide, Unread> {
        let root = beneath(Shared::at(&self.directory), GUIDES)?;
        let metadata = root
            .read(&SharedName::new(METADATA)?)
            .await?
            .ok_or_else(|| Unread::Metadata("is not there".to_owned()))?;
        let mut metadata: Metadata = serde_json::from_slice(&metadata)
            .map_err(|why| Unread::Metadata(format!("is not read: {why}")))?;
        let paths = metadata
            .json_paths
            .remove(section(which))
            .ok_or_else(|| Unread::Metadata(format!("names no {}", section(which))))?;
        let mut held = 0;
        Ok(Guide {
            profiles: Self::guides_as(
                Self::guide_files(
                    &root,
                    &paths.quality_profiles,
                    &mut held,
                    MOST_GUIDE_DIRECTORIES,
                )
                .await?,
            )?,
            formats: Self::guides_as(
                Self::guide_files(
                    &root,
                    &paths.custom_formats,
                    &mut held,
                    MOST_GUIDE_DIRECTORIES,
                )
                .await?,
            )?,
            groups: Self::guides_as(
                Self::guide_files(
                    &root,
                    &paths.custom_format_groups,
                    &mut held,
                    MOST_GUIDE_DIRECTORIES,
                )
                .await?,
            )?,
        })
    }

    /// Refused where Recyclarr reads a configuration or guides beside the ones the
    /// adapter writes and reads, which the answer would leave out.
    async fn alone(&self) -> Result<(), Failure> {
        let settings = self.read(SETTINGS).await?.unwrap_or_default();
        if settings
            .lines()
            .any(|line| line.trim_start().starts_with(PROVIDERS))
        {
            return Err(refused(&format!(
                "{SETTINGS} adds guides beside the official ones"
            )));
        }
        let configs = Shared::at(&self.directory)
            .beneath(SharedName::new(CONFIGS).map_err(unshared)?)
            .names()
            .await
            .map_err(unshared)?;
        if let Some(other) = configs.iter().find(|name| extended(name, &["yml", "yaml"])) {
            return Err(refused(&format!(
                "{CONFIGS}/{} configures Recyclarr beside {CONFIGURATION}",
                other.as_str()
            )));
        }
        Ok(())
    }

    /// When Recyclarr last synced the quality profiles of the curator at `base_url`, in
    /// whole Unix seconds, or none where it never has.
    async fn ran(&self, which: Kind, base_url: &str) -> Result<Option<i64>, Failure> {
        let name = state_name(base_url);
        let state = beneath(
            Shared::at(&self.directory),
            [STATE, section(which), name.as_str()],
        )
        .map_err(unshared)?;
        state
            .modified(&SharedName::new(PROFILES_SYNCED).map_err(unshared)?)
            .await
            .map_err(unshared)
    }
}

#[async_trait]
impl Syncing for Recyclarr {
    async fn apply(&self, profiled: &Profiled) -> Result<Applied, Failure> {
        let configuration = self.configuration().await?;
        let presets = self.presets().await?;
        self.write(&configuration, profiled, presets).await?;
        Ok(Applied::OnRestart)
    }

    async fn applied(&self, which: Kind) -> Result<Option<Preset>, Failure> {
        let configuration = self.configuration().await?;
        let Some(preset) = self.presets().await?.get(which.media_type()).copied() else {
            return Ok(None);
        };
        if names(&configuration, which, guidance(which, preset)) {
            Ok(Some(preset))
        } else {
            Err(customised())
        }
    }

    async fn edited(&self, profiled: &Profiled) -> Result<Option<Edited>, Failure> {
        let presets = self.presets_kept().await?;
        Ok(over(self.held().await?, profiled, &presets)?.1)
    }

    async fn intended(&self, profiled: &Profiled) -> Result<Catalogued, Failure> {
        self.configuration().await?;
        self.alone().await?;
        let base_url = address(&profiled.host, profiled.port)?;
        let (directory, file) = (INCLUDES, guidance(profiled.which, profiled.preset).file());
        let text = Shared::at(&self.directory)
            .beneath(SharedName::new(directory).map_err(unshared)?)
            .read(&SharedName::new(file).map_err(unshared)?)
            .await
            .map_err(unshared)?
            .ok_or_else(|| refused(&format!("{directory}/{file} is not there")))?;
        let text = String::from_utf8(text)
            .map_err(|_| refused(&format!("{directory}/{file} is not text")))?;
        let include =
            include::read(&text).map_err(|why| refused(&format!("{directory}/{file}: {why}")))?;
        let ran = self.ran(profiled.which, &base_url).await?;
        Ok(
            match self
                .guide(profiled.which)
                .await
                .map_err(|why| why.to_string())
                .and_then(|guide| resolved(&include, &guide))
            {
                Ok(intended) => Catalogued::Read {
                    intended: Intended { ran, ..intended },
                },
                Err(why) => Catalogued::Unreadable { why },
            },
        )
    }

    async fn reapply(&self, profiled: &Profiled) -> Result<Reapplied, Failure> {
        let presets = self.presets_kept().await?;
        let (base, replaced) = over(self.held().await?, profiled, &presets)?;
        self.write(&base, profiled, presets).await?;
        Ok(Reapplied {
            replaced,
            applied: Applied::OnRestart,
        })
    }
}

/// What putting `profiled` back over `held` starts from, and the hand edit it replaces
/// beside what it writes, or none where the configuration is the adapter's own.
fn over(
    held: Held,
    profiled: &Profiled,
    presets: &BTreeMap<String, Preset>,
) -> Result<(String, Option<Edited>), Failure> {
    let on_disk = match held {
        Held::Ours(configuration) => {
            rewritten(&configuration, profiled)?;
            return Ok((configuration, None));
        }
        Held::Theirs(on_disk) => on_disk,
    };
    if on_disk.len() > LARGEST_EDIT {
        return Err(refused(&format!(
            "{CONFIGURATION} is larger than the {LARGEST_EDIT} bytes an edit carries"
        )));
    }
    let base = put_back(presets, profiled.which);
    let (preset, _, _) = rewritten(&base, profiled)?;
    Ok((
        base,
        Some(Edited {
            path: CONFIGURATION.to_owned(),
            on_disk,
            preset,
        }),
    ))
}

/// `base` with the curator of `profiled` held to its preset, pointed at it and at its
/// secret, marked as the adapter's: the configuration, the secret's name and the key.
fn rewritten<'a>(base: &str, profiled: &'a Profiled) -> Result<(String, String, &'a str), Failure> {
    let base_url = address(&profiled.host, profiled.port)?;
    let key = key(&profiled.api_key)?;
    let named = format!("{}_api_key", section(profiled.which));
    let written = pointed(
        &rewrite(base, profiled.which, profiled.preset),
        profiled.which,
        &base_url,
        &named,
    );
    Ok((marked(&written), named, key))
}

/// The shipped configuration with every curator but `which` held to the preset kept for
/// it: what putting the profiles back over a hand edit starts from.
fn put_back(presets: &BTreeMap<String, Preset>, which: Kind) -> String {
    presets
        .iter()
        .filter_map(|(media_type, preset)| Some((Kind::for_media_type(media_type)?, *preset)))
        .filter(|(kind, _)| *kind != which)
        .fold(SHIPPED.to_owned(), |configuration, (kind, preset)| {
            rewrite(&configuration, kind, preset)
        })
}

/// The address a curator on `host` and `port` is reached at, where the host is a plain
/// name or address.
fn address(host: &str, port: u16) -> Result<String, Failure> {
    let plain = !host.is_empty()
        && host.len() <= LONGEST_HOST
        && host
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.'))
        && port != 0;
    if plain {
        Ok(format!("http://{host}:{port}"))
    } else {
        Err(refused(&format!(
            "{host:?} on port {port} is not a curator's address"
        )))
    }
}

/// Whether `name` ends in one of `extensions`, matched as Recyclarr's file patterns are
/// on Linux: case and all.
fn extended(name: &SharedName, extensions: &[&str]) -> bool {
    Path::new(name.as_str())
        .extension()
        .and_then(std::ffi::OsStr::to_str)
        .is_some_and(|extension| extensions.contains(&extension))
}

/// The directory `steps` name beneath `root`, one component at a time.
fn beneath<'a>(root: Shared, steps: impl IntoIterator<Item = &'a str>) -> Result<Shared, Unshared> {
    steps.into_iter().try_fold(root, |within, step| {
        Ok(within.beneath(SharedName::new(step)?))
    })
}

/// The directory Recyclarr keeps a curator's state in: the FNV-1a 64-bit hash of its
/// address as written, its bytes least significant first, in hex.
fn state_name(base_url: &str) -> String {
    let hash = base_url.bytes().fold(FNV.0, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(FNV.1)
    });
    hex::encode(hash.to_le_bytes())
}

/// `value`, where it is a key of letters and digits.
fn key(value: &str) -> Result<&str, Failure> {
    if !value.is_empty()
        && value.len() <= LONGEST_KEY
        && value.bytes().all(|byte| byte.is_ascii_alphanumeric())
    {
        Ok(value)
    } else {
        Err(refused("a curator's key is not letters and digits"))
    }
}

/// `configuration`, its first line carrying the digest of the rest.
fn marked(configuration: &str) -> String {
    format!(
        "{MARK}{}\n{configuration}",
        hex::encode(Sha256::digest(configuration.as_bytes()))
    )
}

/// The configuration under the first line of `held`, where `held` is one the adapter
/// wrote and nobody has changed since.
fn ours(held: &str) -> Option<&str> {
    let (first, rest) = held.split_once('\n')?;
    let written = first.strip_prefix(MARK)?;
    (written == hex::encode(Sha256::digest(rest.as_bytes()))).then_some(rest)
}

/// Whether `held` is a configuration the core wrote: the file it shipped, its includes
/// rewritten for some preset of television and some of film.
fn core_wrote(held: &str) -> bool {
    Preset::ALL.into_iter().any(|series| {
        Preset::ALL.into_iter().any(|film| {
            rewrite(&rewrite(CORE_SHIPPED, Kind::Tv, series), Kind::Movies, film) == held
        })
    })
}

/// The refusal of a configuration someone changed by hand.
fn customised() -> Failure {
    refused(&format!(
        "{CONFIGURATION} was changed by hand, so it is left as it is"
    ))
}

/// A refusal saying `detail`.
fn refused(detail: &str) -> Failure {
    Failure::Refused {
        service: SERVICE.to_owned(),
        detail: detail.to_owned(),
    }
}

/// Why the guides were not read, as the catalogue answers it unreadable.
enum Unread {
    /// A guide file or a directory on the way to it could not be read.
    Shared(Unshared),
    /// The guides' metadata could not be read: what is wrong with it.
    Metadata(String),
    /// A guide path holds more directories than are walked.
    Deep {
        /// The guide path, as the metadata names it.
        path: String,
        /// The most directories walked beneath it.
        most: usize,
    },
    /// The guides held more than [`LARGEST_GUIDES`] bytes.
    Larger,
    /// A guide file is not one Recyclarr reads.
    NotGuide {
        /// The file, beneath the guides.
        at: String,
        /// Why, as the reader says.
        why: String,
    },
}

impl From<Unshared> for Unread {
    fn from(why: Unshared) -> Self {
        Self::Shared(why)
    }
}

impl std::fmt::Display for Unread {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Shared(why) => write!(f, "{why}"),
            Self::Metadata(said) => write!(f, "the guides' {METADATA} {said}"),
            Self::Deep { path, most } => write!(f, "{path} holds more than {most} directories"),
            Self::Larger => write!(
                f,
                "the guides are larger than the {LARGEST_GUIDES} bytes read"
            ),
            Self::NotGuide { at, why } => write!(f, "{at} is not a guide file: {why}"),
        }
    }
}

/// A file in Recyclarr's configuration directory that could not be reached: a link or
/// a file that is not plain is refused by name, and a directory that is not there to
/// read or write leaves Recyclarr unavailable.
fn unshared(why: Unshared) -> Failure {
    match why {
        Unshared::Failed(..) => Failure::Unavailable {
            service: SERVICE.to_owned(),
        },
        refusal => refused(&refusal.to_string()),
    }
}

#[cfg(test)]
mod tests;
