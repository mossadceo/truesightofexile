//! Typed bindings for both GPUI windows. Transient input (including incomplete
//! numbers) belongs to its widget. Only a valid edit is sent to the profile.
use crate::{
    atlas_revealer::settings::AtlasSettings,
    settings::{Language, Settings},
};

pub(super) type Fields = &'static [(Field, &'static str, &'static str)];

#[derive(Clone)]
pub(super) enum Field {
    Toggle(Flag),
    Text(TextField),
    Color(ColorField),
    Slider(SliderField),
}

// A fixed switch names its Rust field once. The ID is only used by GPUI.
macro_rules! toggle {
    ($($name:ident).+) => {
        Field::Toggle(Flag::Fixed(
            stringify!($($name).+),
            |s| s.$($name).+,
            |s, checked| s.$($name).+ = checked,
        ))
    };
}
pub(super) use toggle;

#[derive(Clone)]
pub(super) enum Flag {
    Fixed(&'static str, fn(&Settings) -> bool, fn(&mut Settings, bool)),
    RouteTarget(String),
    Biome(usize),
    Border(usize),
    Recruit(usize),
    GroupRoute(usize),
    Stock(usize, String),
}

impl Flag {
    pub fn read(&self, s: &Settings) -> Option<(String, bool)> {
        let atlas = &s.atlas_revealer;
        Some(match self {
            Self::Fixed(id, get, _) => (id.to_string(), get(s)),
            Self::RouteTarget(key) => (format!("target-{key}"), s.styles.get(key)?.path),
            Self::Biome(i) => (format!("biome-{i}"), *atlas.biome_filter.get(*i)?),
            Self::Border(i) => (format!("border-{i}"), atlas.biomes.get(*i)?.show),
            Self::Recruit(i) => (format!("recruit-{i}"), *atlas.recruit_filter.get(*i)?),
            Self::GroupRoute(i) => (format!("group-route-{i}"), atlas.groups.get(*i)?.route),
            Self::Stock(i, key) => (
                format!("stock-{i}-{key}"),
                *atlas.groups.get(*i)?.stock.get(key)?,
            ),
        })
    }

    pub fn set(&self, s: &mut Settings, checked: bool) -> Option<()> {
        let atlas = &mut s.atlas_revealer;
        match self {
            Self::Fixed(_, _, set) => set(s, checked),
            Self::RouteTarget(key) => s.styles.get_mut(key)?.path = checked,
            Self::Biome(i) => *atlas.biome_filter.get_mut(*i)? = checked,
            Self::Border(i) => atlas.biomes.get_mut(*i)?.show = checked,
            Self::Recruit(i) => *atlas.recruit_filter.get_mut(*i)? = checked,
            Self::GroupRoute(i) => atlas.groups.get_mut(*i)?.route = checked,
            Self::Stock(i, key) => *atlas.groups.get_mut(*i)?.stock.get_mut(key)? = checked,
        }
        Some(())
    }
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(super) enum TextField {
    IconSearch,
    TargetSearch,
    RewardSearch,
    NewGroup,
    PresetName,
    AtlasSearch,
    GroupName(usize),
    GroupMap(usize, usize),
    RitualWeight(String),
    BaseWidth,
    BaseHeight,
    LargeScale,
    LargeIconScale,
    LargeX,
    LargeY,
    MiniScale,
    MiniIconScale,
    MiniX,
    MiniY,
    Clip,
    UniformSize,
    IconSize(String),
    LineWidth,
}

impl TextField {
    pub fn value(&self, s: &Settings) -> Option<String> {
        let atlas = &s.atlas_revealer;
        Some(match self {
            Self::IconSearch
            | Self::TargetSearch
            | Self::RewardSearch
            | Self::NewGroup
            | Self::PresetName => return None,
            Self::AtlasSearch => atlas.search.clone(),
            Self::GroupName(i) => atlas.groups.get(*i)?.name.clone(),
            Self::GroupMap(i, j) => atlas.groups.get(*i)?.maps.get(*j)?.clone(),
            Self::RitualWeight(name) => atlas.ritual_weights.get(name)?.to_string(),
            Self::BaseWidth => format!("{:?}", atlas.base_size[0]),
            Self::BaseHeight => format!("{:?}", atlas.base_size[1]),
            Self::LargeScale => format!("{:?}", s.large.scale),
            Self::LargeIconScale => format!("{:?}", s.large.icon_scale),
            Self::LargeX => format!("{:?}", s.large.offset[0]),
            Self::LargeY => format!("{:?}", s.large.offset[1]),
            Self::MiniScale => format!("{:?}", s.mini.scale),
            Self::MiniIconScale => format!("{:?}", s.mini.icon_scale),
            Self::MiniX => format!("{:?}", s.mini.offset[0]),
            Self::MiniY => format!("{:?}", s.mini.offset[1]),
            Self::Clip => s
                .large_clip
                .map(|[l, t, r, b]| format!("[{l},{t},{r},{b}]"))
                .unwrap_or_default(),
            Self::UniformSize => s.uniform_icon_size.to_string(),
            Self::IconSize(name) => s.styles.get(name)?.size.to_string(),
            Self::LineWidth => s.routes.thickness.to_string(),
        })
    }

    pub fn set(&self, s: &mut Settings, input: &str) -> Option<()> {
        let number = input.trim();
        let atlas = &mut s.atlas_revealer;
        match self {
            Self::IconSearch
            | Self::TargetSearch
            | Self::RewardSearch
            | Self::NewGroup
            | Self::PresetName => return None,
            Self::AtlasSearch => atlas.search = input.to_owned(),
            Self::GroupName(i) => atlas.groups.get_mut(*i)?.name = input.to_owned(),
            Self::GroupMap(i, j) => *atlas.groups.get_mut(*i)?.maps.get_mut(*j)? = input.to_owned(),
            Self::RitualWeight(name) => {
                *atlas.ritual_weights.get_mut(name)? = number.parse().ok()?
            }
            Self::BaseWidth => atlas.base_size[0] = number.parse().ok()?,
            Self::BaseHeight => atlas.base_size[1] = number.parse().ok()?,
            Self::LargeScale => s.large.scale = number.parse().ok()?,
            Self::LargeIconScale => s.large.icon_scale = number.parse().ok()?,
            Self::LargeX => s.large.offset[0] = number.parse().ok()?,
            Self::LargeY => s.large.offset[1] = number.parse().ok()?,
            Self::MiniScale => s.mini.scale = number.parse().ok()?,
            Self::MiniIconScale => s.mini.icon_scale = number.parse().ok()?,
            Self::MiniX => s.mini.offset[0] = number.parse().ok()?,
            Self::MiniY => s.mini.offset[1] = number.parse().ok()?,
            Self::Clip if number.is_empty() => s.large_clip = None,
            Self::Clip => s.large_clip = Some(clip(number)?),
            Self::UniformSize => s.uniform_icon_size = number.parse().ok()?,
            Self::IconSize(name) => s.styles.get_mut(name)?.size = number.parse().ok()?,
            Self::LineWidth => s.routes.thickness = number.parse().ok()?,
        }
        Some(())
    }

    pub fn calibration_hint(&self, lang: Language) -> Option<&'static str> {
        Some(match self {
            Self::LargeScale | Self::MiniScale => lang.text("0.01–3 · 1 = масштаб игры", "0.01–3 · 1 = game scale"),
            Self::LargeIconScale | Self::MiniIconScale => lang.text("0–4 · исходное значение 1", "0–4 · default 1"),
            Self::LargeX | Self::MiniX => lang.text("От −8192 до 8192 px · плюс вправо", "−8192 to 8192 px · positive moves right"),
            Self::LargeY | Self::MiniY => lang.text("От −8192 до 8192 px · плюс вниз", "−8192 to 8192 px · positive moves down"),
            Self::Clip => lang.text(
                "От верхнего левого угла окна, в px. Пример 0, 0, 1200, 700. Пустое поле — границы игры.",
                "Pixels from the upper-left corner of the window. Example 0, 0, 1200, 700. Blank uses game bounds.",
            ),
            _ => return None,
        })
    }
}

fn clip(text: &str) -> Option<[i32; 4]> {
    let coords = text.trim().trim_start_matches('[').trim_end_matches(']');
    let coords: Vec<i32> = coords
        .split(',')
        .map(|part| part.trim().parse())
        .collect::<Result<_, _>>()
        .ok()?;
    let [left, top, right, bottom]: [i32; 4] = coords.try_into().ok()?;
    (left < right && top < bottom).then_some([left, top, right, bottom])
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) enum ColorField {
    Text,
    Background,
    Graph,
    Biome(usize),
    GroupText(usize),
    GroupBackground(usize),
}

impl ColorField {
    pub fn value(self, s: &AtlasSettings) -> Option<[u8; 4]> {
        Some(match self {
            Self::Text => s.text,
            Self::Background => s.background,
            Self::Graph => s.graph_color,
            Self::Biome(i) => s.biomes.get(i)?.color,
            Self::GroupText(i) => s.groups.get(i)?.text,
            Self::GroupBackground(i) => s.groups.get(i)?.background,
        })
    }
    pub fn set(self, s: &mut AtlasSettings, rgba: [u8; 4]) -> Option<()> {
        match self {
            Self::Text => s.text = rgba,
            Self::Background => s.background = rgba,
            Self::Graph => s.graph_color = rgba,
            Self::Biome(i) => s.biomes.get_mut(i)?.color = rgba,
            Self::GroupText(i) => s.groups.get_mut(i)?.text = rgba,
            Self::GroupBackground(i) => s.groups.get_mut(i)?.background = rgba,
        }
        Some(())
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) enum SliderField {
    MaxHops(usize),
    IconSize,
    PathThickness,
    BorderThickness,
    Scale,
    RitualFont,
    NudgeX,
    NudgeY,
    GraphX,
    GraphY,
}

impl SliderField {
    pub fn range(self) -> (f32, f32, f32) {
        match self {
            Self::MaxHops(_) => (1., 200., 1.),
            Self::IconSize => (16., 64., 1.),
            Self::PathThickness => (1., 8., 0.1),
            Self::BorderThickness => (1., 6., 0.1),
            Self::Scale | Self::RitualFont => (0.5, 3., 0.01),
            Self::NudgeX | Self::NudgeY => (-60., 60., 0.5),
            Self::GraphX | Self::GraphY => (-200., 200., 1.),
        }
    }

    pub fn value(self, s: &AtlasSettings) -> Option<f32> {
        Some(match self {
            Self::MaxHops(i) => s.groups.get(i)?.max_hops as f32,
            Self::IconSize => s.icon_size,
            Self::PathThickness => s.path_thickness,
            Self::BorderThickness => s.border_thickness,
            Self::Scale => s.scale,
            Self::RitualFont => s.ritual_font_scale,
            Self::NudgeX => s.nudge[0],
            Self::NudgeY => s.nudge[1],
            Self::GraphX => s.graph_offset[0],
            Self::GraphY => s.graph_offset[1],
        })
    }

    pub fn set(self, s: &mut AtlasSettings, v: f32) -> Option<()> {
        match self {
            Self::MaxHops(i) => s.groups.get_mut(i)?.max_hops = v.round() as u16,
            Self::IconSize => s.icon_size = v,
            Self::PathThickness => s.path_thickness = v,
            Self::BorderThickness => s.border_thickness = v,
            Self::Scale => s.scale = v,
            Self::RitualFont => s.ritual_font_scale = v,
            Self::NudgeX => s.nudge[0] = v,
            Self::NudgeY => s.nudge[1] = v,
            Self::GraphX => s.graph_offset[0] = v,
            Self::GraphY => s.graph_offset[1] = v,
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::route_presets::Preset;

    #[test]
    fn calibration_accepts_plain_clip_coordinates_and_keeps_the_other_offset() {
        let mut settings = Settings::default();
        for input in ["0, 0, 1200, 700", "[0, 0, 1200, 700]"] {
            TextField::Clip.set(&mut settings, input).unwrap();
            assert_eq!(settings.large_clip, Some([0, 0, 1200, 700]));
        }
        assert!(
            TextField::Clip
                .set(&mut settings, "10, 0, 5, 700")
                .is_none()
        );
        assert!(TextField::Clip.set(&mut settings, "0, 0, 1200").is_none());
        TextField::Clip.set(&mut settings, " ").unwrap();
        assert_eq!(settings.large_clip, None);
        settings.large.offset = [3.25, -4.5];
        TextField::LargeX.set(&mut settings, "-10.25").unwrap();
        assert_eq!(settings.large.offset, [-10.25, -4.5]);
        for bad in ["8193", "NaN", "-inf", "1e38"] {
            TextField::LargeX.set(&mut settings, bad).unwrap();
            assert!(settings.validate().is_err());
        }
    }

    #[test]
    fn group_and_style_keys_are_literal_and_stale_controls_are_ignored() {
        let mut s = Settings::default();
        let name = "a/~1/custom".to_owned();
        let mut group = s.atlas_revealer.custom_group(name.clone());
        group.stock.insert(name.clone(), true);
        group.maps.push(String::new());
        s.atlas_revealer.groups = vec![group];
        s.styles.insert(name.clone(), Default::default());
        let target = Flag::RouteTarget(name.clone());
        target.set(&mut s, true).unwrap();
        s.remember_route_preset();
        s.apply_route_preset(Preset::Acts);
        s.apply_route_preset(Preset::Personal(0));
        assert!(target.read(&s).unwrap().1);
        let stock = Flag::Stock(0, name.clone());
        stock.set(&mut s, false).unwrap();
        assert!(!stock.read(&s).unwrap().1);
        let map = TextField::GroupMap(0, 0);
        map.set(&mut s, &name).unwrap();
        assert_eq!(map.value(&s), Some(name));
        s.atlas_revealer.groups.clear();
        assert!(map.set(&mut s, "old").is_none());
        assert!(stock.set(&mut s, true).is_none());
        assert!(
            ColorField::GroupBackground(0)
                .set(&mut s.atlas_revealer, [0; 4])
                .is_none()
        );
        assert!(SliderField::MaxHops(0).value(&s.atlas_revealer).is_none());
    }

    #[test]
    fn editable_fields_round_trip_without_changing_other_coordinates() {
        let mut s = Settings::default();
        for field in [
            TextField::LargeScale,
            TextField::MiniScale,
            TextField::LargeIconScale,
            TextField::MiniIconScale,
            TextField::LargeX,
            TextField::LargeY,
            TextField::MiniX,
            TextField::MiniY,
            TextField::BaseWidth,
            TextField::BaseHeight,
        ] {
            field.set(&mut s, "1.25").unwrap();
            assert_eq!(field.value(&s).as_deref(), Some("1.25"), "{field:?}");
            field.set(&mut s, "1.0").unwrap();
        }
        for field in [
            SliderField::MaxHops(0),
            SliderField::IconSize,
            SliderField::PathThickness,
            SliderField::BorderThickness,
            SliderField::Scale,
            SliderField::RitualFont,
            SliderField::NudgeX,
            SliderField::NudgeY,
            SliderField::GraphX,
            SliderField::GraphY,
        ] {
            let (low, high, _) = field.range();
            for v in [high, low] {
                field.set(&mut s.atlas_revealer, v).unwrap();
                assert_eq!(field.value(&s.atlas_revealer), Some(v), "{field:?}");
                s.validate().unwrap();
            }
        }
        for field in [
            ColorField::Text,
            ColorField::Background,
            ColorField::Graph,
            ColorField::Biome(0),
            ColorField::GroupText(1),
            ColorField::GroupBackground(1),
        ] {
            field.set(&mut s.atlas_revealer, [9, 8, 7, 6]).unwrap();
            assert_eq!(field.value(&s.atlas_revealer), Some([9, 8, 7, 6]));
        }
        assert!(TextField::UniformSize.set(&mut s, "256").is_none());
        assert!(TextField::LineWidth.set(&mut s, "-").is_none());
        TextField::UniformSize.set(&mut s, "0").unwrap();
        assert!(s.validate().is_err());
    }
}
