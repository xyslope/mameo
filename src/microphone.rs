use cpal::traits::{DeviceTrait, HostTrait};
use std::fmt;
use std::path::Path;

pub const DEFAULT_DEVICE: &str = "default";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Microphone {
    pub id: String,
    name: String,
    pub connected: bool,
}

impl fmt::Display for Microphone {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.name)
    }
}

pub fn microphones(host: &cpal::Host, selected: &str) -> Vec<Microphone> {
    let mut devices = host
        .input_devices()
        .into_iter()
        .flatten()
        .filter_map(|device| {
            Some(Microphone {
                id: device.id().ok()?.to_string(),
                name: device.description().ok()?.name().to_owned(),
                connected: true,
            })
        })
        .collect::<Vec<_>>();
    devices.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
    for group in devices.chunk_by_mut(|a, b| a.name == b.name) {
        if group.len() > 1 {
            for (index, device) in group.iter_mut().enumerate() {
                device.name = format!("{} ({})", device.name, index + 1);
            }
        }
    }
    devices.insert(
        0,
        Microphone {
            id: DEFAULT_DEVICE.into(),
            name: "Windows の既定".into(),
            connected: true,
        },
    );
    if !devices.iter().any(|device| device.id == selected) {
        devices.push(Microphone {
            id: selected.into(),
            name: "選択中のマイク（未接続）".into(),
            connected: false,
        });
    }
    devices
}

pub fn save_selection(path: &Path, selected: &str) -> Result<(), String> {
    crate::with_config_write_lock(|| {
        let source = match std::fs::read_to_string(path) {
            Ok(source) => source,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => return Err(error.to_string()),
        };
        let mut document = source
            .parse::<toml_edit::DocumentMut>()
            .map_err(|error| error.to_string())?;
        document["microphone_device"] = toml_edit::value(selected);
        crate::write_config(path, &document.to_string()).map_err(|error| error.to_string())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changing_microphones_preserves_other_settings_and_comments() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config.toml");
        std::fs::write(
            &path,
            "# keep this comment\nmicrophone_mode = \"timeout\"\ncustom = 42\n",
        )
        .unwrap();

        save_selection(&path, "wasapi:example").unwrap();
        let source = std::fs::read_to_string(path).unwrap();
        let config: crate::Config = toml::from_str(&source).unwrap();
        assert_eq!(config.microphone_device, "wasapi:example");
        assert_eq!(config.microphone_mode, crate::MicrophoneMode::Timeout);
        assert!(source.contains("# keep this comment"));
        assert!(source.contains("custom = 42"));
    }
}
