//! Reads the field names of every config section struct, so the validator knows which keys the code really reads.

use anyhow::Result;
use serde::de;
use serde::de::{Deserialize, Deserializer, Visitor};

/// Checks that a table can be turned into one config section struct.
type SectionCheck = Box<dyn Fn(&toml::Table) -> Result<(), String>>;

/// One settings struct that reads (part of) a section.
pub(super) struct Reader {
    pub(super) section: &'static str,
    pub(super) fields: Vec<&'static str>,
    /// Can this table (only keys of this reader) be turned into the struct?
    pub(super) check: SectionCheck,
}

/// A deserializer that only reports the field names of the struct it is asked to read.
struct FieldProbe(std::cell::RefCell<Vec<&'static str>>);

#[derive(Debug)]
struct Stop;
impl std::fmt::Display for Stop {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("probe done")
    }
}

impl std::error::Error for Stop {}

impl de::Error for Stop {
    fn custom<T: std::fmt::Display>(_: T) -> Self {
        Stop
    }
}

impl<'de> Deserializer<'de> for &FieldProbe {
    type Error = Stop;
    fn deserialize_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        fields: &'static [&'static str],
        _: V,
    ) -> Result<V::Value, Stop> {
        *self.0.borrow_mut() = fields.to_vec();
        Err(Stop)
    }
    fn deserialize_any<V: Visitor<'de>>(self, _: V) -> Result<V::Value, Stop> {
        Err(Stop)
    }
    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string bytes byte_buf option unit unit_struct
        newtype_struct seq tuple tuple_struct map enum identifier ignored_any
    }
}

fn fields_of<T: for<'de> Deserialize<'de>>() -> Vec<&'static str> {
    let p = FieldProbe(Default::default());
    let _ = T::deserialize(&p);
    let v = p.0.borrow().clone();
    v
}

fn reader<T: serde::de::DeserializeOwned>(section: &'static str) -> Reader {
    Reader {
        section,
        fields: fields_of::<T>(),
        check: Box::new(|t| {
            toml::Value::Table(t.clone())
                .try_into::<T>()
                .map(|_| ())
                .map_err(|e| e.message().to_owned())
        }),
    }
}

/// Every section the code reads, with the struct(s) that read it. A new `section("name")` call needs a row here
/// (a test in this file fails otherwise) and its keys belong in `deploy/config.example.toml`.
pub(super) fn registry() -> Vec<Reader> {
    use crate::services as s;
    vec![
        reader::<crate::voice::VoiceConfig>("voice"),
        reader::<crate::buttons::ButtonsConfig>("buttons"),
        reader::<crate::ui::weather::WeatherConfig>("weather"),
        reader::<s::calendar::CalendarConfig>("calendar"),
        reader::<s::email::EmailConfig>("email"),
        reader::<s::presence::PresenceConfig>("presence"),
        reader::<s::briefing::BriefingConfig>("briefing"),
        reader::<s::dexa_link::DexaLinkConfig>("dexa_link"),
        reader::<crate::ui::pack::DisplayConfig>("display"),
        reader::<s::power::PowerConfig>("power"),
        reader::<s::leds::LedConfig>("leds"),
        reader::<crate::voice::offline::OfflineVoiceConfig>("offline_voice"),
        reader::<crate::knob::KnobConfig>("knob"),
        reader::<s::radar::RadarConfig>("radar"),
        reader::<s::matrix::MatrixConfig>("matrix"),
        reader::<s::ntfy::NtfyConfig>("ntfy"),
        reader::<s::watchdog::WatchdogConfig>("watchdog"),
        reader::<s::offline_ai::OfflineAiConfig>("offline_ai"),
        reader::<s::cinema::MoviesConfig>("movies"),
        reader::<s::slides::DesktopConfig>("desktop"),
        reader::<s::link::LinkConfig>("link"),
        reader::<s::guards::FanGuardConfig>("fan_guard"),
        reader::<s::guards::UsbGuardConfig>("usb_guard"),
        reader::<s::guards::TravelModeConfig>("travel_mode"),
        reader::<s::slides::MarketsConfig>("markets"),
        reader::<s::netsetup::HotspotConfig>("hotspot"),
        reader::<s::daily::GuestWifiConfig>("guest_wifi"),
        reader::<s::receipts::ReceiptsConfig>("receipts"),
        reader::<s::callsign::CallSignConfig>("call_sign"),
        reader::<s::news::NewsConfig>("news"),
        reader::<crate::voice::tts::NightVoiceConfig>("voice_night"),
        reader::<s::term::TermConfig>("terminal"),
        reader::<s::tunnels::TunnelConfig>("tunnels"),
        reader::<s::mixer::MixerConfig>("mixer"),
        reader::<s::musicsync::MusicLibConfig>("music"),
        reader::<s::musicsync::MusicServerConfig>("music_server"),
        reader::<s::lock::LockConfig>("lock"),
        reader::<s::power_save::PowerSaveConfig>("power_save"),
        reader::<s::school::SchoolConfig>("school"),
        reader::<s::lectures::SchoolTimetableHolder>("school"),
        reader::<s::lectures::LecturesConfig>("lectures"),
        reader::<s::carry::CarryConfig>("carry"),
        reader::<s::web_panel::access::WebConfig>("web"),
        reader::<s::backup::BackupConfig>("backup"),
    ]
}
