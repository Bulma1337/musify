//! The icons in `assets/icons` (Lucide, ISC). Made by `scripts/export-icons.mjs`; do not edit.

macro_rules! icons {
    ($($name:ident => $file:literal,)+) => {
        /// A Lucide icon.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Icon {
            $($name,)+
        }

        impl Icon {
            pub(crate) const fn file(self) -> &'static str {
                match self {
                    $(Self::$name => $file,)+
                }
            }

            pub(crate) fn svg(file: &str) -> Option<&'static str> {
                match file {
                    $($file => Some(include_str!(concat!("../../../assets/icons/", $file, ".svg"))),)+
                    _ => None,
                }
            }
        }
    };
}

icons! {
    ArrowDownShort => "arrow-down-short",
    ArrowDownUp => "arrow-down-up",
    ArrowRight => "arrow-right",
    AudioWaveform => "audio-waveform",
    CalendarDays => "calendar-days",
    ChartColumn => "chart-column",
    Check => "check",
    ChevronDown => "chevron-down",
    ChevronLeft => "chevron-left",
    ChevronRight => "chevron-right",
    ChevronUp => "chevron-up",
    CircleAlert => "circle-alert",
    CircleArrowDown => "circle-arrow-down",
    CircleCheck => "circle-check",
    CirclePlus => "circle-plus",
    CircleX => "circle-x",
    Clock3 => "clock-3",
    Compass => "compass",
    Copy => "copy",
    Disc3 => "disc-3",
    Ellipsis => "ellipsis",
    Eye => "eye",
    EyeOff => "eye-off",
    FileUp => "file-up",
    Flame => "flame",
    Folder => "folder",
    FolderInput => "folder-input",
    FolderMinus => "folder-minus",
    FolderOpen => "folder-open",
    FolderPlus => "folder-plus",
    Globe => "globe",
    Heart => "heart",
    History => "history",
    House => "house",
    ImageDown => "image-down",
    ImageOff => "image-off",
    ImagePlus => "image-plus",
    Info => "info",
    Layers => "layers",
    Library => "library",
    ListEnd => "list-end",
    ListMusic => "list-music",
    ListPlus => "list-plus",
    ListStart => "list-start",
    ListX => "list-x",
    Loader2 => "loader-2",
    Lock => "lock",
    LogOut => "log-out",
    Maximize2 => "maximize-2",
    Mic2 => "mic-2",
    MicVocal => "mic-vocal",
    Minimize2 => "minimize-2",
    Minus => "minus",
    MonitorSpeaker => "monitor-speaker",
    Moon => "moon",
    Music => "music",
    PanelRight => "panel-right",
    Pause => "pause",
    Pencil => "pencil",
    PictureInPicture2 => "picture-in-picture-2",
    Pin => "pin",
    PinOff => "pin-off",
    Play => "play",
    Plus => "plus",
    RefreshCw => "refresh-cw",
    Repeat => "repeat",
    Repeat1 => "repeat-1",
    RotateCcw => "rotate-ccw",
    RotateCw => "rotate-cw",
    Save => "save",
    SaveAll => "save-all",
    Search => "search",
    Settings => "settings",
    Share2 => "share-2",
    ShieldCheck => "shield-check",
    Shuffle => "shuffle",
    SkipBack => "skip-back",
    SkipForward => "skip-forward",
    SlidersHorizontal => "sliders-horizontal",
    Sparkles => "sparkles",
    Speaker => "speaker",
    SpinnerArc => "spinner-arc",
    SpinnerRing => "spinner-ring",
    Square => "square",
    Sunrise => "sunrise",
    Trash2 => "trash-2",
    Trophy => "trophy",
    Tv => "tv",
    Upload => "upload",
    Volume => "volume",
    Volume1 => "volume-1",
    Volume2 => "volume-2",
    VolumeX => "volume-x",
    WifiOff => "wifi-off",
    X => "x",
}
