//! What a script asks of its host. Front ends map their builtins onto these
//! (KSP `play_note`, a UVI `playNote`); the engine implements each once.
//! Pure actions (arithmetic, array search and sort) never reach the host:
//! the VM evaluates them ([`crate::pure`]).
//!
//! Units, whatever the front end: tuning in millicents (100000 = a semitone),
//! volume in millidecibels, pan in per mille (-1000..=1000), time in
//! microseconds. An event argument is an event id, [`event::ALL`] or
//! [`event::BY_MARKS`] with mark bits.

/// Event addressing and parameter ids shared by every front end: KSP's
/// numbering, measured in the native oracle (ksp_constants.py).
pub mod event {
    /// Every live event (event ids are positive).
    pub const ALL: i32 = -1;
    /// Flag: the low bits are marks; the argument means every event carrying one.
    pub const BY_MARKS: i32 = 0x2000_0000;
    /// Every group; so does any group past the last.
    pub const ALL_GROUPS: i32 = -1;

    /// MIDI object: the event the position marker is on (`$CURRENT_EVENT`).
    pub const CURRENT: i32 = 0;
    /// MIDI object: flag; the low bits are a track (`by_track`).
    pub const BY_TRACK: i32 = 0x4000_0000;
    /// MIDI object event parameters, as Kontakt 8.13 reads them
    /// (probes/ksp/zone_and_detect.kspp).
    pub const MIDI_CHANNEL: i32 = 11;
    pub const MIDI_COMMAND: i32 = 12;
    pub const MIDI_BYTE_1: i32 = 13;
    pub const MIDI_BYTE_2: i32 = 14;
    pub const POS: i32 = 21;
    pub const TRACK_NR: i32 = 22;
    pub const NOTE_LENGTH: i32 = 24;
    pub const ID: i32 = 25;

    /// `0..=3` are free for the script.
    pub const CUSTOM_LAST: i32 = 3;
    pub const VOLUME: i32 = 4;
    pub const PAN: i32 = 5;
    pub const TUNE: i32 = 6;
    pub const NOTE: i32 = 7;
    /// Read only: -1 for a note from outside, else the script slot that played it.
    pub const SOURCE: i32 = 8;
    pub const VELOCITY: i32 = 9;
    /// A note event's release velocity, 0..=127 (constants.tsv).
    pub const REL_VELOCITY: i32 = 27;
    pub const ALLOW_GROUP: i32 = 10;
    /// With `*_arr`: the value for a "from script" modulator, ±1 000 000.
    pub const MOD_VALUE: i32 = 30;
    /// `$EVENT_PAR_MOD_VALUE_EX_ID`: the same with no clamp (measured, see
    /// constants.tsv).
    pub const MOD_VALUE_EX: i32 = 34;
    /// Per-note MPE pitch bend in millicents (`100_000` = 1 semitone).
    pub const MPE_PITCH: i32 = 35;
    /// Per-note MPE pressure (`0..=1_000_000`).
    pub const MPE_PRESSURE: i32 = 36;
    /// Per-note MPE slide / timbre (`0..=1_000_000`).
    pub const MPE_SLIDE: i32 = 37;
    /// Redirected output type (`$OUTPUT_TYPE_*`, read-only).
    pub const OUTPUT_TYPE: i32 = 38;
    /// Redirected output channel/bus/aux index (read-only).
    pub const OUTPUT_INDEX: i32 = 39;
    /// `$EVENT_PAR_CUSTOM` with `*_arr`: custom parameters 0..=15.
    pub const CUSTOM: i32 = 28;
    /// Before the note starts: only zones in this slot start; -1 (the
    /// default) starts any.
    pub const ZONE_SLOT: i32 = 15;
    /// Read only: microseconds into its zone's sample its first voice plays.
    pub const PLAY_POS: i32 = 1026;
    /// Read only: the number of the zone its first voice plays (its format's
    /// numbering), -1 before a voice starts.
    pub const ZONE_ID: i32 = 1027;
    /// Before the note starts: microseconds into the sample its voices start
    /// at, as `play_note`'s offset (not a KSP parameter: UVI's
    /// `setSampleOffset` after `playNote`).
    pub const START_OFFSET: i32 = 4096;
}

/// Dedicated control parameter IDs handled directly by the engine runtime.
pub mod control {
    /// `$CONTROL_PAR_KEY`: MIDI key (`0..=127`) bound to trigger/activate a UI control.
    pub const KEY: i32 = 0x0200_0001;
    /// `$CONTROL_PAR_WAVETABLE`: group index bound to a wavetable UI control.
    pub const WAVETABLE: i32 = 0x0200_0002;
}

macro_rules! actions {
    (pure { $($(#[$pdoc:meta])* $pid:ident,)* } host { $($(#[$hdoc:meta])* $hid:ident,)* }) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        #[repr(u16)]
        pub enum Action { $($(#[$pdoc])* $pid,)* $($(#[$hdoc])* $hid,)* }

        const ALL: &[Action] = &[$(Action::$pid,)* $(Action::$hid,)*];
        const PURE_COUNT: u16 = [$(Action::$pid),*].len() as u16;
    };
}

impl Action {
    #[must_use]
    pub fn id(self) -> u16 {
        self as u16
    }

    #[must_use]
    pub fn from_id(id: u16) -> Option<Self> {
        ALL.get(usize::from(id)).copied()
    }

    /// Every action, in id order.
    #[must_use]
    pub fn all() -> &'static [Self] {
        ALL
    }

    /// Whether the VM answers this action itself, without the host.
    #[must_use]
    #[inline]
    pub const fn is_pure(self) -> bool {
        (self as u16) < PURE_COUNT
    }
}

actions! {
    pure {
        // Arithmetic (pure).
        Abs,
        InRange,
        Sgn,
        Signbit,
        Round,
        Floor,
        Ceil,
        Sqrt,
        Cbrt,
        Exp,
        Exp2,
        Log,
        Log2,
        Log10,
        Sin,
        Cos,
        Tan,
        Asin,
        Acos,
        Atan,
        Pow,
        Msb,
        Lsb,
        // Arrays (pure).
        Search,
        Sort,
        ArrayEqual,
    }
    host {
        // Host state.
        Random,
        MsToTicks,
        TicksToMs,
        LoadArray,
        SaveArray,
        LoadArrayStr,
        SaveArrayStr,
        ReadPersistentVar,
        // Events.
        PlayNote,
        NoteOff,
        IgnoreEvent,
        ChangeVol,
        ChangeTune,
        ChangePan,
        ChangeVelo,
        ChangeNote,
        FadeIn,
        FadeOut,
        SetEventPar,
        GetEventPar,
        SetEventParArr,
        GetEventParArr,
        AllowGroup,
        DisallowGroup,
        ByMarks,
        SetEventMark,
        DeleteEventMark,
        GetEventMark,
        EventStatus,
        GetEventIds,
        IgnoreController,
        IgnoreMidi,
        SetMidi,
        SetController,
        SetNoteController,
        SetRpn,
        SetNrpn,
        ResetRlsTrigCounter,
        WillNeverTerminate,
        RedirectOutput,
        /// A group's live level: `(group, millidecibels)`, at most -200 dB is
        /// silence. The group's settings, not a note's.
        GroupVolume,
        /// `(group, per mille)`.
        GroupPan,
        /// `(group, millicents)`.
        GroupTune,
        /// An output bus's live level: `(bus, millidecibels)`, at most -200 dB
        /// is silence.
        BusVolume,
        /// A route's live amount: `(key, millionths)`, set on every group route
        /// whose name holds the word `#key`, in its kind's unit (semitones,
        /// pan, octaves of depth, ...).
        RouteAmount,
        /// An effect's bypass: `(where, index, slot, on)`, where 0 is group
        /// `index`'s inserts, 1 bus `index`'s rack, 2 the instrument's inserts.
        EffectBypass,
        /// A gain effect's level: `(where, index, slot, millionths)`, placed as
        /// for [`Action::EffectBypass`].
        EffectGain,
        /// An effect control's value: `(where, index, slot, control, thousandths)`,
        /// placed as for [`Action::EffectBypass`]; the control is an
        /// `ir::EffectParam` code.
        EffectField,
        // Time.
        /// Microseconds the transport takes for a number of MIDI ticks: `wait_ticks`
        /// compiles to this and a `wait`.
        TicksToMicros,
        WaitAsync,
        StopWait,
        ResetKspTimer,
        SetListener,
        ChangeListenerPar,
        // MIDI file object.
        MfGetFirst,
        MfGetLast,
        MfGetNext,
        MfGetPrev,
        MfGetNextAt,
        MfGetPrevAt,
        MfGetId,
        MfGetCommand,
        MfSetCommand,
        MfGetByteOne,
        MfSetByteOne,
        MfGetByteTwo,
        MfSetByteTwo,
        MfGetChannel,
        MfSetChannel,
        MfGetPos,
        MfSetPos,
        MfGetLength,
        MfSetLength,
        MfGetTrackIdx,
        MfSetTrackIdx,
        MfGetEventPar,
        MfSetEventPar,
        MfGetNumTracks,
        MfGetBufferSize,
        MfSetBufferSize,
        MfInsertEvent,
        MfRemoveEvent,
        MfGetMark,
        MfSetMark,
        MfSetExportArea,
        MfSetNumExportAreas,
        MfCopyExportArea,
        MfReset,
        MfInsertFile,
        SaveMidiFile,
        LoadMidiFile,
        MfGetLastFilename,
        ByTrack,
        // Groups, zones, modules and engine parameters.
        FindGroup,
        GetGroupIdx,
        GroupName,
        GetNumZones,
        GetZoneId,
        GetSampleLength,
        IsZoneEmpty,
        GetZonePar,
        SetZonePar,
        PurgeGroup,
        GetPurgeState,
        FindMod,
        FindTarget,
        GetModIdx,
        GetTargetIdx,
        GetEnginePar,
        GetEngineParDisp,
        GetEngineParDispExt,
        SetEnginePar,
        GetEngineParM,
        GetEngineParDispM,
        SetEngineParM,
        GetVoiceLimit,
        SetVoiceLimit,
        OutputChannelName,
        GetScale,
        GetScaleName,
        SubscribeAsync,
        SetGlobalKey,
        SetGlobalScale,
        LoadIrSample,
        FindZone,
        LoadNativeUi,
        LoadPerformanceView,
        // User interface.
        AttachLevelMeter,
        SetControlPar,
        SetControlParStr,
        SetControlParReal,
        SetControlParArr,
        SetControlParStrArr,
        SetControlParRealArr,
        GetControlPar,
        GetControlParStr,
        GetControlParReal,
        GetControlParArr,
        GetControlParStrArr,
        GetControlParRealArr,
        SetText,
        AddTextLine,
        SetKnobLabel,
        SetKnobUnit,
        SetKnobDefval,
        SetControlHelp,
        MoveControl,
        MoveControlPx,
        HidePart,
        AddMenuItem,
        SetMenuItemStr,
        SetMenuItemVisibility,
        SetMenuItemValue,
        GetMenuItemStr,
        GetMenuItemValue,
        GetMenuItemVisibility,
        SetTableStepsShown,
        AttachZone,
        SetSkinOffset,
        SetUiColor,
        SetUiHeight,
        SetUiHeightPx,
        SetUiWidthPx,
        SetScriptTitle,
        MakePerfview,
        ExposeControls,
        SetSnapshotType,
        ShowLibraryTab,
        SetUiWfProperty,
        GetUiWfProperty,
        GetFontId,
        GetFolder,
        FsGetFilename,
        FsNavigate,
        SetNksNavName,
        SetNksNavPar,
        ResetNksNav,
        // Keyboard display.
        SetKeyColor,
        SetKeyName,
        SetKeyType,
        SetKeyPressed,
        SetKeyPressedSupport,
        GetKeyColor,
        GetKeyName,
        GetKeyType,
        GetKeyTriggerstate,
        SetKeyrange,
        RemoveKeyrange,
        SetPolyAt,
        GetKeyrangeMinNote,
        GetKeyrangeMaxNote,
        GetKeyrangeName,
        SetMapEditorEventColor,
        LoadKompleteUi,
        GetSample,
        SetSample,
        SetNumUserZones,
        GetZoneStatus,
        GetSelZonesIdx,
        GetLoopPar,
        SetLoopPar,
        DetectKey,
        DetectPitch,
        DetectLoudness,
        DetectPeak,
        DetectRms,
        DetectTempo,
        DetectSampleType,
        DetectDrumType,
        DetectInstrumentType,
        // Diagnostics.
        Message,
        DisableLogging,
        WatchVar,
        WatchArrayIdx,
        InstPerfviewId,
        AsyncStrValue,
        Db3DatabaseDir,
        RootPanel,
        SqlitePath,
        // Program global storage, shared by every script slot.
        PgsCreateKey,
        PgsKeyExists,
        PgsSetKeyVal,
        PgsGetKeyVal,
        PgsCreateStrKey,
        PgsStrKeyExists,
        PgsSetStrKeyVal,
        PgsGetStrKeyVal,
        // System variables, read in the running callback.
        EventId,
        EventNote,
        EventVelocity,
        NoteHeld,
        CcNum,
        PitchBend,
        PolyAtNum,
        NcNum,
        NcNote,
        NcValue,
        MidiCommand,
        MidiByte1,
        MidiByte2,
        RpnAddress,
        RpnValue,
        MidiChannel,
        EngineUptime,
        KspTimer,
        CallbackType,
        CallbackId,
        SignalType,
        AsyncId,
        AsyncExitStatus,
        DurationQuarter,
        DurationEighth,
        DurationSixteenth,
        DurationQuarterTriplet,
        DurationEighthTriplet,
        DurationSixteenthTriplet,
        DurationBar,
        SongPosition,
        SignatureNum,
        SignatureDenom,
        TransportRunning,
        Bpm,
        Tempo,
        CurrentScriptSlot,
        UiIdVar,
        PlayedVoicesTotal,
        PlayedVoicesInst,
        DistanceBarStart,
        BarStartPosition,
        NumGroups,
        NumZones,
        NumOutputChannels,
        MouseOverControl,
        ControlParIdx,
        MouseEventType,
        DateYear,
        DateMonth,
        DateDay,
        TimeHour,
        TimeMinute,
        TimeSecond,
        // System arrays: the index is the argument.
        KeyDown,
        Cc,
        CcTouched,
        PolyAt,
        GroupsSelected,
        GroupsAffected,
        UserZoneIds,
        NumUserZones,
        KeyDownOct,
        EventParAt,
        // Appended rather than filed with their neighbours: an action's id is its
        // position, and ids appear in traces and in the engine's per-action
        // counts, so a new one goes on the end.
        //
        // `%NOTE_DURATION[key]`: microseconds since the newest live note on that
        // key started (the KSP manual's time-and-transport array). A script that
        // reads it failed to compile without it, so its `on init` never ran.
        NoteDuration,
        // `hide_inst_icon` and `dont_use_machine_mode`: answered, nothing to do
        // (the engine's host-only list).
        HideInstIcon,
        DontUseMachineMode,
        // Milliseconds since the engine started, with the fraction
        // (`1000 * samples / rate`): notes one frame apart read apart.
        // `EngineUptime` is the same clock in whole milliseconds.
        EngineMs,
        // A file the player picks in the editor (UVI `browseForFile`): ints
        // (save 1, open 0), text the file type (`.ext`); an async id.
        PickFile,
        // The pick with async id int 0: its file name as text once picked, 0
        // when cancelled, nothing while the player is still choosing.
        PickedFile,
        // A library response into a placed convolution (UVI `loadImpulse`):
        // ints `(where, index, slot)` as for `EffectBypass`, text the file. The
        // engine finds it by name as `LoadIrSample` does.
        LoadImpulse,
        // A placed convolution's response prepared again: ints `(where, index,
        // slot)` as for `EffectBypass`, the knob (1 the share of the response
        // kept, 2 predelay in ms) and its value in millionths.
        ImpulseKnob,
        // A line's play law: ints (voice group, glide scope, notes at once with
        // 0 no limit, legato, returns, glides, glides only legato, resumes);
        // flags 0 or 1.
        VoiceLine,
        // A number of a glide scope: ints (scope, knob: 1 seconds, 2 per
        // semitone, 3 curve, value in millionths).
        GlideKnob,
        // A group's amplitude envelope as a script sets it: ints (group,
        // attack, hold, decay, sustain level, release, attack shape, fall
        // shape, silent delay before the attack); times in microseconds,
        // the rest in millionths.
        AmpEnvelope,
        // A point of breakpoint envelope `index` of a group: ints (group,
        // index, point, microseconds, level and curve in millionths).
        EnvelopePoint,
        // `!NI_DND_ITEMS_AUDIO`, `_MIDI`, `_ARRAY` at int 0: the path of a file
        // dropped on a mouse area, as text.
        DndItemsAudio,
        DndItemsMidi,
        DndItemsArray,
        // `num_elements` of those: how many files of kind int 0 (0 audio, 1
        // MIDI, 2 array) the drop holds.
        DndItemsCount,
        // LFO `index` of a group: ints (group, index, wave, five wave numbers
        // as f32 bits, rate kind, rate in millionths, clock). Wave −1 keeps
        // it, 0 sine, 1 triangle, 2 falling saw, 3 rising ramp, 4 square (high
        // for the first number of the cycle), 5 random, 6 Lorenz (σ, ρ, β,
        // step, scale), 7 Rössler (a, b, c, step, scale). Rate kind −1 keeps
        // it, 0 Hz, 1 beats a cycle; clock −1 keeps it, 0 free, 1 per voice.
        LfoSet,
        // A modelled effect's live knob: ints `(where, index, slot, knob_index, value_f32_bits)`,
        // placed as for `EffectBypass`. Rebuilds the slot through its registered `ModelId`.
        EffectKnob,
        // Zone slice queries: slice count, start/length in microseconds, and loop
        // start/end slice indices and repeat counts.
        NumSlicesZone,
        ZoneSliceStart,
        ZoneSliceLength,
        ZoneSliceIdxLoopStart,
        ZoneSliceIdxLoopEnd,
        ZoneSliceLoopCount,
        /// Current audio engine sample rate in Hz.
        SampleRate,
        /// Dynamic length of `%GROUPS_AFFECTED` (count of allowed groups).
        NumGroupsAffected,
        /// Dynamic length of `%GROUPS_SELECTED` (count of instrument groups).
        NumGroupsSelected,
        /// Dynamic BPM-aware `wait_ticks(ticks)` suspension.
        WaitTicks,
    }
}
