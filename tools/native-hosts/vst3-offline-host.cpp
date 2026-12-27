// Deterministic offline VST3 audio + MIDI-out + optional HWND UI capture host.
//
// Compiles cleanly with zero external VST3 SDK headers on both Linux and Win64 (MinGW/Wine):
//   Linux:
//     g++ -std=c++17 -O2 vst3-offline-host.cpp -ldl -pthread -o vst3-offline-host
//   Windows (for running Win64 Kontakt 8 / UVI Workstation / SD3 under Wine):
//     x86_64-w64-mingw32-g++ -std=c++17 -O2 -static vst3-offline-host.cpp -lole32 -lgdi32 -luser32 -o vst3-offline-host.exe
//
// Usage:
//   vst3-offline-host --plugin PATH [--probe-only] [--state FILE] [--dump-state FILE]
//       [--events FILE] [--out-wav FILE] [--out-midi FILE] [--out-json FILE]
//       [--rate 48000] [--block-size 256] [--duration 4.0] [--warmup-blocks 0]
//       [--load-wait-ms 0] [--process-mode offline|realtime]
//       [--screenshot OUT.bmp] [--gui-wait-ms 1500] [--gui-bootstrap-sec 0]

#include <algorithm>
#include <array>
#include <chrono>
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <fstream>
#include <iostream>
#include <sstream>
#include <string>
#include <thread>
#include <unordered_map>
#include <vector>

#ifdef _WIN32
#ifndef NOMINMAX
#define NOMINMAX
#endif
#include <windows.h>
#include <objbase.h>
#define VST3_CALL __stdcall
#else
#include <dlfcn.h>
#define VST3_CALL
#endif

namespace vst3 {

using int8 = int8_t;
using uint8 = uint8_t;
using int16 = int16_t;
using uint16 = uint16_t;
using int32 = int32_t;
using uint32 = uint32_t;
using int64 = int64_t;
using uint64 = uint64_t;
using char8 = char;
using char16 = char16_t;
using tresult = int32;
using TBool = uint8;
using TUID = int8[16];
using FIDString = const char*;
using ParamID = uint32;
using ParamValue = double;
using SampleRate = double;
using TSamples = int64;
using TQuarterNotes = double;
using SpeakerArrangement = uint64;
using String128 = char16[128];

#ifdef _WIN32
constexpr tresult kResultOk = 0;
constexpr tresult kResultTrue = 0;
constexpr tresult kResultFalse = 1;
constexpr tresult kNoInterface = static_cast<tresult>(0x80004002L);
constexpr tresult kInvalidArgument = static_cast<tresult>(0x80070057L);
constexpr tresult kNotImplemented = static_cast<tresult>(0x80004001L);
#else
constexpr tresult kResultOk = 0;
constexpr tresult kResultTrue = 0;
constexpr tresult kResultFalse = 1;
constexpr tresult kNoInterface = -1;
constexpr tresult kInvalidArgument = 2;
constexpr tresult kNotImplemented = 3;
#endif

constexpr int32 kAudio = 0;
constexpr int32 kEvent = 1;
constexpr int32 kInput = 0;
constexpr int32 kOutput = 1;

constexpr int32 kRealtime = 0;
constexpr int32 kPrefetch = 1;
constexpr int32 kOffline = 2;

constexpr int32 kSample32 = 0;
constexpr int32 kSample64 = 1;

constexpr uint16 kNoteOnEvent = 0;
constexpr uint16 kNoteOffEvent = 1;
constexpr uint16 kPolyPressureEvent = 3;
constexpr uint16 kLegacyMIDICCOutEvent = 65535;

constexpr int16 kAfterTouch = 128;
constexpr int16 kPitchBend = 129;

constexpr uint32 kPlaying = 1u << 1;
constexpr uint32 kContTimeValid = 1u << 17;
constexpr uint32 kProjectTimeMusicValid = 1u << 9;
constexpr uint32 kBarPositionValid = 1u << 11;
constexpr uint32 kTempoValid = 1u << 10;
constexpr uint32 kTimeSigValid = 1u << 13;

struct UID {
    TUID b;
    static constexpr UID from(uint32 l1, uint32 l2, uint32 l3, uint32 l4) {
#ifdef _WIN32
        return UID{{
            static_cast<int8>(l1 & 0xFF),
            static_cast<int8>((l1 >> 8) & 0xFF),
            static_cast<int8>((l1 >> 16) & 0xFF),
            static_cast<int8>((l1 >> 24) & 0xFF),
            static_cast<int8>((l2 >> 16) & 0xFF),
            static_cast<int8>((l2 >> 24) & 0xFF),
            static_cast<int8>(l2 & 0xFF),
            static_cast<int8>((l2 >> 8) & 0xFF),
            static_cast<int8>((l3 >> 24) & 0xFF),
            static_cast<int8>((l3 >> 16) & 0xFF),
            static_cast<int8>((l3 >> 8) & 0xFF),
            static_cast<int8>(l3 & 0xFF),
            static_cast<int8>((l4 >> 24) & 0xFF),
            static_cast<int8>((l4 >> 16) & 0xFF),
            static_cast<int8>((l4 >> 8) & 0xFF),
            static_cast<int8>(l4 & 0xFF),
        }};
#else
        return UID{{
            static_cast<int8>((l1 >> 24) & 0xFF),
            static_cast<int8>((l1 >> 16) & 0xFF),
            static_cast<int8>((l1 >> 8) & 0xFF),
            static_cast<int8>(l1 & 0xFF),
            static_cast<int8>((l2 >> 24) & 0xFF),
            static_cast<int8>((l2 >> 16) & 0xFF),
            static_cast<int8>((l2 >> 8) & 0xFF),
            static_cast<int8>(l2 & 0xFF),
            static_cast<int8>((l3 >> 24) & 0xFF),
            static_cast<int8>((l3 >> 16) & 0xFF),
            static_cast<int8>((l3 >> 8) & 0xFF),
            static_cast<int8>(l3 & 0xFF),
            static_cast<int8>((l4 >> 24) & 0xFF),
            static_cast<int8>((l4 >> 16) & 0xFF),
            static_cast<int8>((l4 >> 8) & 0xFF),
            static_cast<int8>(l4 & 0xFF),
        }};
#endif
    }
};

static bool uid_eq(const TUID a, const TUID b) {
    return std::memcmp(a, b, 16) == 0;
}

static std::string uid_hex(const TUID u) {
    static const char* hex = "0123456789ABCDEF";
    std::string out(32, '0');
    for (int i = 0; i < 16; ++i) {
        uint8 v = static_cast<uint8>(u[i]);
        out[2 * i] = hex[v >> 4];
        out[2 * i + 1] = hex[v & 0xF];
    }
    return out;
}

constexpr UID IID_FUnknown = UID::from(0x00000000, 0x00000000, 0xC0000000, 0x00000046);
constexpr UID IID_IPluginFactory = UID::from(0x7A4D811C, 0x52114A1F, 0xAED9D2EE, 0x0B43BF9F);
constexpr UID IID_IComponent = UID::from(0xE831FF31, 0xF2D54301, 0x928EBBEE, 0x25697802);
constexpr UID IID_IAudioProcessor = UID::from(0x42043F99, 0xB7DA453C, 0xA569E79D, 0x9AAEC33D);
constexpr UID IID_IEditController = UID::from(0xDCD7BBE3, 0x7742448D, 0xA874AACC, 0x979C759E);
constexpr UID IID_IMidiMapping = UID::from(0xDF0FF9F7, 0x49B74669, 0xB63AB732, 0x7ADBF5E5);
constexpr UID IID_IBStream = UID::from(0xC3BF6EA2, 0x30994752, 0x9B6BF990, 0x1EE33E9B);
constexpr UID IID_IEventList = UID::from(0x3A2C4214, 0x346349FE, 0xB2C4F397, 0xB9695A44);
constexpr UID IID_IParameterChanges = UID::from(0xA4779663, 0x0BB64A56, 0xB44384A8, 0x466FEB9D);
constexpr UID IID_IParamValueQueue = UID::from(0x01263A18, 0xED074F6F, 0x98C9D356, 0x4686F9BA);
constexpr UID IID_IHostApplication = UID::from(0x58E595CC, 0xDB2D4969, 0x8B6AAF8C, 0x36A664E5);
constexpr UID IID_IConnectionPoint = UID::from(0x70A4156F, 0x6E6E4026, 0x989148BF, 0xAA60D8D1);
constexpr UID IID_IComponentHandler = UID::from(0x93A0BEA3, 0x0BD045DB, 0x8E890B0C, 0xC1E46AC6);
constexpr UID IID_IPlugView = UID::from(0x5BC32507, 0xD06049EA, 0xA6151B52, 0x2B755B29);
constexpr UID IID_IPlugFrame = UID::from(0x367FAF01, 0xAFA94693, 0x8D4DA2A0, 0xED0882A3);

struct PFactoryInfo {
    char8 vendor[64];
    char8 url[256];
    char8 email[128];
    int32 flags;
};

struct PClassInfo {
    TUID cid;
    int32 cardinality;
    char8 category[32];
    char8 name[64];
};

struct BusInfo {
    int32 mediaType;
    int32 direction;
    int32 channelCount;
    String128 name;
    int32 busType;
    uint32 flags;
};

struct ProcessSetup {
    int32 processMode;
    int32 symbolicSampleSize;
    int32 maxSamplesPerBlock;
    SampleRate sampleRate;
};

struct AudioBusBuffers {
    int32 numChannels;
    uint64 silenceFlags;
    union {
        float** channelBuffers32;
        double** channelBuffers64;
    };
};

struct Chord {
    uint8 keyNote;
    uint8 rootNote;
    int16 chordMask;
};

struct FrameRate {
    uint32 framesPerSecond;
    uint32 flags;
};

struct ProcessContext {
    uint32 state;
    double sampleRate;
    TSamples projectTimeSamples;
    int64 systemTime;
    TSamples continousTimeSamples;
    TQuarterNotes projectTimeMusic;
    TQuarterNotes barPositionMusic;
    TQuarterNotes cycleStartMusic;
    TQuarterNotes cycleEndMusic;
    double tempo;
    int32 timeSigNumerator;
    int32 timeSigDenominator;
    Chord chord;
    int32 smpteOffsetSubframes;
    FrameRate frameRate;
    int32 samplesToNextClock;
};

struct NoteOnEvent {
    int16 channel;
    int16 pitch;
    float tuning;
    float velocity;
    int32 length;
    int32 noteId;
};

struct NoteOffEvent {
    int16 channel;
    int16 pitch;
    float velocity;
    int32 noteId;
    float tuning;
};

struct PolyPressureEvent {
    int16 channel;
    int16 pitch;
    float pressure;
    int32 noteId;
};

struct LegacyMIDICCOutEvent {
    uint8 controlNumber;
    int8 channel;
    int8 value;
    int8 value2;
};

struct Event {
    int32 busIndex;
    int32 sampleOffset;
    TQuarterNotes ppqPosition;
    uint16 flags;
    uint16 type;
    union {
        NoteOnEvent noteOn;
        NoteOffEvent noteOff;
        PolyPressureEvent polyPressure;
        LegacyMIDICCOutEvent midiCCOut;
        uint8 raw[32];
    };
};

struct ProcessData {
    int32 processMode;
    int32 symbolicSampleSize;
    int32 numSamples;
    int32 numInputs;
    int32 numOutputs;
    AudioBusBuffers* inputs;
    AudioBusBuffers* outputs;
    void* inputParameterChanges;
    void* outputParameterChanges;
    void* inputEvents;
    void* outputEvents;
    ProcessContext* processContext;
};

struct ViewRect {
    int32 left;
    int32 top;
    int32 right;
    int32 bottom;
};

struct FUnknownVtbl {
    tresult(VST3_CALL* queryInterface)(void* self, const TUID iid, void** obj);
    uint32(VST3_CALL* addRef)(void* self);
    uint32(VST3_CALL* release)(void* self);
};

struct IPluginFactoryVtbl {
    FUnknownVtbl base;
    tresult(VST3_CALL* getFactoryInfo)(void* self, PFactoryInfo* info);
    int32(VST3_CALL* countClasses)(void* self);
    tresult(VST3_CALL* getClassInfo)(void* self, int32 index, PClassInfo* info);
    tresult(VST3_CALL* createInstance)(void* self, FIDString cid, FIDString iid, void** obj);
};

struct IPluginBaseVtbl {
    FUnknownVtbl base;
    tresult(VST3_CALL* initialize)(void* self, void* context);
    tresult(VST3_CALL* terminate)(void* self);
};

struct IComponentVtbl {
    IPluginBaseVtbl base;
    tresult(VST3_CALL* getControllerClassId)(void* self, TUID classId);
    tresult(VST3_CALL* setIoMode)(void* self, int32 mode);
    int32(VST3_CALL* getBusCount)(void* self, int32 type, int32 dir);
    tresult(VST3_CALL* getBusInfo)(void* self, int32 type, int32 dir, int32 index, BusInfo* bus);
    tresult(VST3_CALL* getRoutingInfo)(void* self, void* inInfo, void* outInfo);
    tresult(VST3_CALL* activateBus)(void* self, int32 type, int32 dir, int32 index, TBool state);
    tresult(VST3_CALL* setActive)(void* self, TBool state);
    tresult(VST3_CALL* setState)(void* self, void* state);
    tresult(VST3_CALL* getState)(void* self, void* state);
};

struct IAudioProcessorVtbl {
    FUnknownVtbl base;
    tresult(VST3_CALL* setBusArrangements)(void* self, SpeakerArrangement* inputs, int32 numIns, SpeakerArrangement* outputs, int32 numOuts);
    tresult(VST3_CALL* getBusArrangement)(void* self, int32 dir, int32 index, SpeakerArrangement* arr);
    tresult(VST3_CALL* canProcessSampleSize)(void* self, int32 symbolicSampleSize);
    uint32(VST3_CALL* getLatencySamples)(void* self);
    tresult(VST3_CALL* setupProcessing)(void* self, ProcessSetup* setup);
    tresult(VST3_CALL* setProcessing)(void* self, TBool state);
    tresult(VST3_CALL* process)(void* self, ProcessData* data);
    uint32(VST3_CALL* getTailSamples)(void* self);
};

struct IEditControllerVtbl {
    IPluginBaseVtbl base;
    tresult(VST3_CALL* setComponentState)(void* self, void* state);
    tresult(VST3_CALL* setState)(void* self, void* state);
    tresult(VST3_CALL* getState)(void* self, void* state);
    int32(VST3_CALL* getParameterCount)(void* self);
    tresult(VST3_CALL* getParameterInfo)(void* self, int32 paramIndex, void* info);
    tresult(VST3_CALL* getParamStringByValue)(void* self, ParamID id, ParamValue valueNormalized, String128 string);
    tresult(VST3_CALL* getParamValueByString)(void* self, ParamID id, char16* string, ParamValue* valueNormalized);
    ParamValue(VST3_CALL* normalizedParamToPlain)(void* self, ParamID id, ParamValue valueNormalized);
    ParamValue(VST3_CALL* plainParamToNormalized)(void* self, ParamID id, ParamValue plainValue);
    ParamValue(VST3_CALL* getParamNormalized)(void* self, ParamID id);
    tresult(VST3_CALL* setParamNormalized)(void* self, ParamID id, ParamValue value);
    tresult(VST3_CALL* setComponentHandler)(void* self, void* handler);
    void*(VST3_CALL* createView)(void* self, FIDString name);
};

struct IMidiMappingVtbl {
    FUnknownVtbl base;
    tresult(VST3_CALL* getMidiControllerAssignment)(void* self, int32 busIndex, int16 channel, int16 midiControllerNumber, ParamID* id);
};

struct IConnectionPointVtbl {
    FUnknownVtbl base;
    tresult(VST3_CALL* connect)(void* self, void* other);
    tresult(VST3_CALL* disconnect)(void* self, void* other);
    tresult(VST3_CALL* notify)(void* self, void* message);
};

struct IBStreamVtbl {
    FUnknownVtbl base;
    tresult(VST3_CALL* read)(void* self, void* buffer, int32 numBytes, int32* numBytesRead);
    tresult(VST3_CALL* write)(void* self, void* buffer, int32 numBytes, int32* numBytesWritten);
    tresult(VST3_CALL* seek)(void* self, int64 pos, int32 mode, int64* result);
    tresult(VST3_CALL* tell)(void* self, int64* pos);
};

struct IEventListVtbl {
    FUnknownVtbl base;
    int32(VST3_CALL* getEventCount)(void* self);
    tresult(VST3_CALL* getEvent)(void* self, int32 index, Event* e);
    tresult(VST3_CALL* addEvent)(void* self, Event* e);
};

struct IParamValueQueueVtbl {
    FUnknownVtbl base;
    ParamID(VST3_CALL* getParameterId)(void* self);
    int32(VST3_CALL* getPointCount)(void* self);
    tresult(VST3_CALL* getPoint)(void* self, int32 index, int32* sampleOffset, ParamValue* value);
    tresult(VST3_CALL* addPoint)(void* self, int32 sampleOffset, ParamValue value, int32* index);
};

struct IParameterChangesVtbl {
    FUnknownVtbl base;
    int32(VST3_CALL* getParameterCount)(void* self);
    void*(VST3_CALL* getParameterData)(void* self, int32 index);
    void*(VST3_CALL* addParameterData)(void* self, const ParamID* id, int32* index);
};

struct IHostApplicationVtbl {
    FUnknownVtbl base;
    tresult(VST3_CALL* getName)(void* self, String128 name);
    tresult(VST3_CALL* createInstance)(void* self, TUID cid, TUID iid, void** obj);
};

struct IComponentHandlerVtbl {
    FUnknownVtbl base;
    tresult(VST3_CALL* beginEdit)(void* self, ParamID id);
    tresult(VST3_CALL* performEdit)(void* self, ParamID id, ParamValue valueNormalized);
    tresult(VST3_CALL* endEdit)(void* self, ParamID id);
    tresult(VST3_CALL* restartComponent)(void* self, int32 flags);
};

struct IPlugViewVtbl {
    FUnknownVtbl base;
    tresult(VST3_CALL* isPlatformTypeSupported)(void* self, FIDString type);
    tresult(VST3_CALL* attached)(void* self, void* parent, FIDString type);
    tresult(VST3_CALL* removed)(void* self);
    tresult(VST3_CALL* onWheel)(void* self, float distance);
    tresult(VST3_CALL* onKeyDown)(void* self, char16 key, int16 keyCode, int16 modifiers);
    tresult(VST3_CALL* onKeyUp)(void* self, char16 key, int16 keyCode, int16 modifiers);
    tresult(VST3_CALL* getSize)(void* self, ViewRect* size);
    tresult(VST3_CALL* onSize)(void* self, ViewRect* newSize);
    tresult(VST3_CALL* onFocus)(void* self, TBool state);
    tresult(VST3_CALL* setFrame)(void* self, void* frame);
    tresult(VST3_CALL* canResize)(void* self);
    tresult(VST3_CALL* checkSizeConstraint)(void* self, ViewRect* rect);
};

struct IPlugFrameVtbl {
    FUnknownVtbl base;
    tresult(VST3_CALL* resizeView)(void* self, void* view, ViewRect* newSize);
};

// ---------------- Host COM implementations ----------------

static uint32 VST3_CALL dummy_ref(void*) { return 1; }

struct MemoryStream {
    IBStreamVtbl* vtbl;
    std::vector<uint8_t> bytes;
    int64 cursor = 0;

    static tresult VST3_CALL qi(void* self, const TUID iid, void** obj) {
        if (uid_eq(iid, IID_FUnknown.b) || uid_eq(iid, IID_IBStream.b)) {
            *obj = self;
            return kResultOk;
        }
        *obj = nullptr;
        return kNoInterface;
    }
    static tresult VST3_CALL read(void* self, void* buf, int32 n, int32* got) {
        auto* s = static_cast<MemoryStream*>(self);
        if (n < 0) return kInvalidArgument;
        int64 avail = static_cast<int64>(s->bytes.size()) - s->cursor;
        int64 take = std::max<int64>(0, std::min<int64>(n, avail));
        if (take > 0) std::memcpy(buf, s->bytes.data() + s->cursor, static_cast<size_t>(take));
        s->cursor += take;
        if (got) *got = static_cast<int32>(take);
        return kResultOk;
    }
    static tresult VST3_CALL write(void* self, void* buf, int32 n, int32* wrote) {
        auto* s = static_cast<MemoryStream*>(self);
        if (n < 0) return kInvalidArgument;
        size_t end = static_cast<size_t>(s->cursor) + static_cast<size_t>(n);
        if (end > s->bytes.size()) s->bytes.resize(end);
        if (n > 0) std::memcpy(s->bytes.data() + s->cursor, buf, static_cast<size_t>(n));
        s->cursor += n;
        if (wrote) *wrote = n;
        return kResultOk;
    }
    static tresult VST3_CALL seek(void* self, int64 pos, int32 mode, int64* res) {
        auto* s = static_cast<MemoryStream*>(self);
        int64 base = (mode == 1) ? s->cursor : (mode == 2 ? static_cast<int64>(s->bytes.size()) : 0);
        int64 next = base + pos;
        if (next < 0 || next > static_cast<int64>(s->bytes.size())) return kInvalidArgument;
        s->cursor = next;
        if (res) *res = next;
        return kResultOk;
    }
    static tresult VST3_CALL tell(void* self, int64* pos) {
        if (pos) *pos = static_cast<MemoryStream*>(self)->cursor;
        return kResultOk;
    }
};
static IBStreamVtbl g_stream_vtbl = {{MemoryStream::qi, dummy_ref, dummy_ref}, MemoryStream::read, MemoryStream::write, MemoryStream::seek, MemoryStream::tell};

struct EventListImpl {
    IEventListVtbl* vtbl;
    std::vector<Event> events;

    static tresult VST3_CALL qi(void* self, const TUID iid, void** obj) {
        if (uid_eq(iid, IID_FUnknown.b) || uid_eq(iid, IID_IEventList.b)) {
            *obj = self;
            return kResultOk;
        }
        *obj = nullptr;
        return kNoInterface;
    }
    static int32 VST3_CALL count(void* self) {
        return static_cast<int32>(static_cast<EventListImpl*>(self)->events.size());
    }
    static tresult VST3_CALL get(void* self, int32 i, Event* e) {
        auto* l = static_cast<EventListImpl*>(self);
        if (i < 0 || static_cast<size_t>(i) >= l->events.size()) return kInvalidArgument;
        *e = l->events[static_cast<size_t>(i)];
        return kResultOk;
    }
    static tresult VST3_CALL add(void* self, Event* e) {
        static_cast<EventListImpl*>(self)->events.push_back(*e);
        return kResultOk;
    }
};
static IEventListVtbl g_event_list_vtbl = {{EventListImpl::qi, dummy_ref, dummy_ref}, EventListImpl::count, EventListImpl::get, EventListImpl::add};

struct ParamQueueImpl {
    IParamValueQueueVtbl* vtbl;
    ParamID id = 0;
    std::vector<std::pair<int32, ParamValue>> points;

    static tresult VST3_CALL qi(void* self, const TUID iid, void** obj) {
        if (uid_eq(iid, IID_FUnknown.b) || uid_eq(iid, IID_IParamValueQueue.b)) {
            *obj = self;
            return kResultOk;
        }
        *obj = nullptr;
        return kNoInterface;
    }
    static ParamID VST3_CALL get_id(void* self) { return static_cast<ParamQueueImpl*>(self)->id; }
    static int32 VST3_CALL count(void* self) { return static_cast<int32>(static_cast<ParamQueueImpl*>(self)->points.size()); }
    static tresult VST3_CALL get_point(void* self, int32 i, int32* offset, ParamValue* val) {
        auto* q = static_cast<ParamQueueImpl*>(self);
        if (i < 0 || static_cast<size_t>(i) >= q->points.size()) return kInvalidArgument;
        *offset = q->points[static_cast<size_t>(i)].first;
        *val = q->points[static_cast<size_t>(i)].second;
        return kResultOk;
    }
    static tresult VST3_CALL add_point(void* self, int32 offset, ParamValue val, int32* idx) {
        auto* q = static_cast<ParamQueueImpl*>(self);
        q->points.emplace_back(offset, val);
        if (idx) *idx = static_cast<int32>(q->points.size()) - 1;
        return kResultOk;
    }
};
static IParamValueQueueVtbl g_param_queue_vtbl = {
    {ParamQueueImpl::qi, dummy_ref, dummy_ref},
    ParamQueueImpl::get_id,
    ParamQueueImpl::count,
    ParamQueueImpl::get_point,
    ParamQueueImpl::add_point,
};

struct ParamChangesImpl {
    IParameterChangesVtbl* vtbl;
    std::vector<ParamQueueImpl> queues;

    void clear() { queues.clear(); }
    void push(ParamID id, int32 offset, ParamValue val) {
        for (auto& q : queues) {
            if (q.id == id) {
                q.points.emplace_back(offset, val);
                return;
            }
        }
        ParamQueueImpl q{&g_param_queue_vtbl, id, {{offset, val}}};
        queues.push_back(std::move(q));
    }

    static tresult VST3_CALL qi(void* self, const TUID iid, void** obj) {
        if (uid_eq(iid, IID_FUnknown.b) || uid_eq(iid, IID_IParameterChanges.b)) {
            *obj = self;
            return kResultOk;
        }
        *obj = nullptr;
        return kNoInterface;
    }
    static int32 VST3_CALL count(void* self) { return static_cast<int32>(static_cast<ParamChangesImpl*>(self)->queues.size()); }
    static void* VST3_CALL get_data(void* self, int32 i) {
        auto* pc = static_cast<ParamChangesImpl*>(self);
        if (i < 0 || static_cast<size_t>(i) >= pc->queues.size()) return nullptr;
        return &pc->queues[static_cast<size_t>(i)];
    }
    static void* VST3_CALL add_data(void* self, const ParamID* id, int32* idx) {
        auto* pc = static_cast<ParamChangesImpl*>(self);
        for (size_t i = 0; i < pc->queues.size(); ++i) {
            if (pc->queues[i].id == *id) {
                if (idx) *idx = static_cast<int32>(i);
                return &pc->queues[i];
            }
        }
        pc->queues.push_back(ParamQueueImpl{&g_param_queue_vtbl, *id, {}});
        if (idx) *idx = static_cast<int32>(pc->queues.size()) - 1;
        return &pc->queues.back();
    }
};
static IParameterChangesVtbl g_param_changes_vtbl = {
    {ParamChangesImpl::qi, dummy_ref, dummy_ref},
    ParamChangesImpl::count,
    ParamChangesImpl::get_data,
    ParamChangesImpl::add_data,
};

struct HostAppImpl {
    IHostApplicationVtbl* vtbl;
    static tresult VST3_CALL qi(void* self, const TUID iid, void** obj) {
        if (uid_eq(iid, IID_FUnknown.b) || uid_eq(iid, IID_IHostApplication.b)) {
            *obj = self;
            return kResultOk;
        }
        *obj = nullptr;
        return kNoInterface;
    }
    static tresult VST3_CALL get_name(void*, String128 out) {
        const char* s = "KontraOfflineOracle";
        std::memset(out, 0, sizeof(String128));
        for (size_t i = 0; s[i] && i < 127; ++i) out[i] = static_cast<char16>(s[i]);
        return kResultOk;
    }
    static tresult VST3_CALL create_instance(void*, TUID, TUID, void** obj) {
        *obj = nullptr;
        return kNotImplemented;
    }
};
static IHostApplicationVtbl g_host_app_vtbl = {{HostAppImpl::qi, dummy_ref, dummy_ref}, HostAppImpl::get_name, HostAppImpl::create_instance};

struct ComponentHandlerImpl {
    IComponentHandlerVtbl* vtbl;
    static tresult VST3_CALL qi(void* self, const TUID iid, void** obj) {
        if (uid_eq(iid, IID_FUnknown.b) || uid_eq(iid, IID_IComponentHandler.b)) {
            *obj = self;
            return kResultOk;
        }
        *obj = nullptr;
        return kNoInterface;
    }
    static tresult VST3_CALL begin_edit(void*, ParamID) { return kResultOk; }
    static tresult VST3_CALL perform_edit(void*, ParamID, ParamValue) { return kResultOk; }
    static tresult VST3_CALL end_edit(void*, ParamID) { return kResultOk; }
    static tresult VST3_CALL restart_component(void*, int32) { return kResultOk; }
};
static IComponentHandlerVtbl g_handler_vtbl = {
    {ComponentHandlerImpl::qi, dummy_ref, dummy_ref},
    ComponentHandlerImpl::begin_edit,
    ComponentHandlerImpl::perform_edit,
    ComponentHandlerImpl::end_edit,
    ComponentHandlerImpl::restart_component,
};

#ifdef _WIN32
struct PlugFrameImpl {
    IPlugFrameVtbl* vtbl;
    HWND hwnd = nullptr;
    static tresult VST3_CALL qi(void* self, const TUID iid, void** obj) {
        if (uid_eq(iid, IID_FUnknown.b) || uid_eq(iid, IID_IPlugFrame.b)) {
            *obj = self;
            return kResultOk;
        }
        *obj = nullptr;
        return kNoInterface;
    }
    static tresult VST3_CALL resize_view(void* self, void*, ViewRect* r) {
        auto* f = static_cast<PlugFrameImpl*>(self);
        if (f->hwnd && r) {
            SetWindowPos(f->hwnd, nullptr, 0, 0, r->right - r->left, r->bottom - r->top, SWP_NOMOVE | SWP_NOZORDER);
        }
        return kResultOk;
    }
};
static IPlugFrameVtbl g_plug_frame_vtbl = {{PlugFrameImpl::qi, dummy_ref, dummy_ref}, PlugFrameImpl::resize_view};
#endif

}  // namespace vst3

// ---------------- Utilities: WAV, .vstpreset, schedule ----------------

struct ScheduledEvent {
    int64_t sample = 0;
    std::string kind;
    int channel = 0;
    int a = 0;        // pitch / cc / param_id
    double b = 0.0;   // velocity / cc_val / pitch_bend / norm_val
    float tuning = 0.0f;
    int note_id = -1;
};

struct RecordedMidiOut {
    int64_t sample_offset = 0;
    int channel = 0;
    std::string kind;
    int note = 0;
    int value = 0;
};

static std::vector<uint8_t> read_file_bytes(const std::string& path) {
    std::ifstream in(path, std::ios::binary);
    if (!in) return {};
    return std::vector<uint8_t>(std::istreambuf_iterator<char>(in), std::istreambuf_iterator<char>());
}

static bool write_file_bytes(const std::string& path, const std::vector<uint8_t>& data) {
    std::ofstream out(path, std::ios::binary);
    if (!out) return false;
    out.write(reinterpret_cast<const char*>(data.data()), static_cast<std::streamsize>(data.size()));
    return static_cast<bool>(out);
}

static uint32_t read_u32_le(const uint8_t* p) {
    return uint32_t(p[0]) | (uint32_t(p[1]) << 8) | (uint32_t(p[2]) << 16) | (uint32_t(p[3]) << 24);
}
static int64_t read_i64_le(const uint8_t* p) {
    uint64_t lo = read_u32_le(p);
    uint64_t hi = read_u32_le(p + 4);
    return static_cast<int64_t>(lo | (hi << 32));
}

// Parse standard Steinberg .vstpreset container if present; otherwise treat file as raw component state.
static void parse_state_file(
    const std::vector<uint8_t>& raw,
    std::vector<uint8_t>& comp_state,
    std::vector<uint8_t>& ctrl_state,
    bool& is_vstpreset
) {
    is_vstpreset = false;
    comp_state.clear();
    ctrl_state.clear();
    if (raw.size() >= 48 && std::memcmp(raw.data(), "VST3", 4) == 0) {
        int64_t list_offset = read_i64_le(raw.data() + 40);
        if (list_offset >= 48 && static_cast<size_t>(list_offset + 8) <= raw.size() &&
            std::memcmp(raw.data() + list_offset, "List", 4) == 0) {
            uint32_t count = read_u32_le(raw.data() + list_offset + 4);
            size_t pos = static_cast<size_t>(list_offset + 8);
            for (uint32_t i = 0; i < count && pos + 20 <= raw.size(); ++i, pos += 20) {
                const char* tag = reinterpret_cast<const char*>(raw.data() + pos);
                int64_t off = read_i64_le(raw.data() + pos + 4);
                int64_t sz = read_i64_le(raw.data() + pos + 12);
                if (off >= 0 && sz >= 0 && static_cast<size_t>(off + sz) <= raw.size()) {
                    if (std::memcmp(tag, "Comp", 4) == 0) {
                        comp_state.assign(raw.begin() + off, raw.begin() + off + sz);
                    } else if (std::memcmp(tag, "Cont", 4) == 0) {
                        ctrl_state.assign(raw.begin() + off, raw.begin() + off + sz);
                    }
                }
            }
            if (!comp_state.empty() || !ctrl_state.empty()) {
                is_vstpreset = true;
                return;
            }
        }
    }
    comp_state = raw;
}

static bool write_wav_f32(const std::string& path, const std::vector<float>& interleaved_lr, uint32_t sample_rate) {
    std::ofstream out(path, std::ios::binary);
    if (!out) return false;
    uint32_t data_bytes = static_cast<uint32_t>(interleaved_lr.size() * sizeof(float));
    uint32_t fmt_size = 16;
    uint32_t riff_size = 4 + (8 + fmt_size) + (8 + data_bytes);
    uint16_t audio_fmt = 3;  // IEEE float
    uint16_t channels = 2;
    uint16_t bits = 32;
    uint16_t block_align = channels * (bits / 8);
    uint32_t byte_rate = sample_rate * block_align;
    auto w32 = [&](uint32_t v) { out.write(reinterpret_cast<const char*>(&v), 4); };
    auto w16 = [&](uint16_t v) { out.write(reinterpret_cast<const char*>(&v), 2); };
    out.write("RIFF", 4); w32(riff_size); out.write("WAVE", 4);
    out.write("fmt ", 4); w32(fmt_size); w16(audio_fmt); w16(channels);
    w32(sample_rate); w32(byte_rate); w16(block_align); w16(bits);
    out.write("data", 4); w32(data_bytes);
    out.write(reinterpret_cast<const char*>(interleaved_lr.data()), static_cast<std::streamsize>(data_bytes));
    return static_cast<bool>(out);
}

static std::vector<ScheduledEvent> load_events(const std::string& path) {
    std::vector<ScheduledEvent> out;
    std::ifstream in(path);
    std::string line;
    int auto_note_id = 1;
    while (std::getline(in, line)) {
        auto hash = line.find('#');
        if (hash != std::string::npos) line.resize(hash);
        std::istringstream ss(line);
        std::string kind;
        if (!(ss >> kind)) continue;
        ScheduledEvent ev;
        ev.kind = kind;
        if (kind == "note_on") {
            ss >> ev.sample >> ev.channel >> ev.a >> ev.b;
            if (!(ss >> ev.tuning)) ev.tuning = 0.0f;
            if (!(ss >> ev.note_id)) ev.note_id = auto_note_id++;
            out.push_back(ev);
        } else if (kind == "note_off") {
            ss >> ev.sample >> ev.channel >> ev.a >> ev.b;
            if (!(ss >> ev.note_id)) ev.note_id = -1;
            out.push_back(ev);
        } else if (kind == "cc" || kind == "pitch_bend" || kind == "aftertouch") {
            ss >> ev.sample >> ev.channel >> ev.a >> ev.b;
            out.push_back(ev);
        } else if (kind == "param") {
            ss >> ev.sample >> ev.a >> ev.b;
            out.push_back(ev);
        }
    }
    std::stable_sort(out.begin(), out.end(), [](const ScheduledEvent& x, const ScheduledEvent& y) {
        return x.sample < y.sample;
    });
    return out;
}

static std::string json_escape(const std::string& s) {
    std::string out;
    out.reserve(s.size() + 8);
    for (unsigned char c : s) {
        if (c == '"') out += "\\\"";
        else if (c == '\\') out += "\\\\";
        else if (c == '\n') out += "\\n";
        else if (c == '\r') out += "\\r";
        else if (c >= 0x20 && c < 0x7F) out.push_back(static_cast<char>(c));
    }
    return out;
}

#ifdef _WIN32
static bool save_hwnd_bmp(HWND hwnd, int width, int height, const std::string& path) {
    HDC hdc_win = GetDC(hwnd);
    HDC hdc_mem = CreateCompatibleDC(hdc_win);
    HBITMAP hbm = CreateCompatibleBitmap(hdc_win, width, height);
    HGDIOBJ old = SelectObject(hdc_mem, hbm);
    BOOL ok = PrintWindow(hwnd, hdc_mem, 2 /* PW_RENDERFULLCONTENT */);
    if (!ok) {
        ok = BitBlt(hdc_mem, 0, 0, width, height, hdc_win, 0, 0, SRCCOPY);
    }
    BITMAPINFOHEADER bi{};
    bi.biSize = sizeof(bi);
    bi.biWidth = width;
    bi.biHeight = -height;  // top-down
    bi.biPlanes = 1;
    bi.biBitCount = 24;
    bi.biCompression = BI_RGB;
    int stride = ((width * 3 + 3) & ~3);
    std::vector<uint8_t> pixels(static_cast<size_t>(stride) * static_cast<size_t>(height));
    GetDIBits(hdc_mem, hbm, 0, height, pixels.data(), reinterpret_cast<BITMAPINFO*>(&bi), DIB_RGB_COLORS);
    SelectObject(hdc_mem, old);
    DeleteObject(hbm);
    DeleteDC(hdc_mem);
    ReleaseDC(hwnd, hdc_win);

    BITMAPFILEHEADER bf{};
    bf.bfType = 0x4D42;
    bf.bfOffBits = sizeof(BITMAPFILEHEADER) + sizeof(BITMAPINFOHEADER);
    bf.bfSize = bf.bfOffBits + static_cast<DWORD>(pixels.size());
    std::ofstream out(path, std::ios::binary);
    if (!out) return false;
    out.write(reinterpret_cast<const char*>(&bf), sizeof(bf));
    out.write(reinterpret_cast<const char*>(&bi), sizeof(bi));
    out.write(reinterpret_cast<const char*>(pixels.data()), static_cast<std::streamsize>(pixels.size()));
    return static_cast<bool>(out);
}
#endif

int main(int argc, char** argv) {
    std::string plugin_path;
    std::string state_path;
    std::string dump_state_path;
    std::string events_path;
    std::string out_wav;
    std::string out_midi;
    std::string out_json;
    std::string screenshot_path;
    std::string process_mode_str = "offline";
    bool probe_only = false;
    double sample_rate = 48000.0;
    int block_size = 256;
    double duration_s = 3.0;
    int warmup_blocks = 0;
    int load_wait_ms = 0;
#ifdef _WIN32
    int gui_wait_ms = 1500;
    int gui_bootstrap_sec = 0;
#else
    (void)0;
    int gui_wait_ms = 1500;
    int gui_bootstrap_sec = 0;
    (void)gui_wait_ms;
    (void)gui_bootstrap_sec;
#endif

    for (int i = 1; i < argc; ++i) {
        std::string arg = argv[i];
        auto next = [&]() -> std::string {
            if (i + 1 >= argc) {
                std::fprintf(stderr, "Missing value for %s\n", arg.c_str());
                std::exit(2);
            }
            return argv[++i];
        };
        if (arg == "--plugin") plugin_path = next();
        else if (arg == "--state") state_path = next();
        else if (arg == "--dump-state") dump_state_path = next();
        else if (arg == "--events") events_path = next();
        else if (arg == "--out-wav") out_wav = next();
        else if (arg == "--out-midi") out_midi = next();
        else if (arg == "--out-json") out_json = next();
        else if (arg == "--screenshot") screenshot_path = next();
        else if (arg == "--process-mode") process_mode_str = next();
        else if (arg == "--rate") sample_rate = std::stod(next());
        else if (arg == "--block-size") block_size = std::stoi(next());
        else if (arg == "--duration") duration_s = std::stod(next());
        else if (arg == "--warmup-blocks") warmup_blocks = std::stoi(next());
        else if (arg == "--load-wait-ms") load_wait_ms = std::stoi(next());
        else if (arg == "--gui-wait-ms") gui_wait_ms = std::stoi(next());
        else if (arg == "--gui-bootstrap-sec") gui_bootstrap_sec = std::stoi(next());
        else if (arg == "--probe-only") probe_only = true;
        else if (arg == "--help" || arg == "-h") {
            std::puts("usage: vst3-offline-host --plugin PATH [--probe-only] [--state FILE] [--dump-state FILE] "
                      "[--events FILE] [--out-wav FILE] [--out-midi FILE] [--out-json FILE] "
                      "[--rate 48000] [--block-size 256] [--duration 3.0] [--warmup-blocks 0] "
                      "[--load-wait-ms 0] [--process-mode offline|realtime] [--screenshot OUT.bmp]");
            return 0;
        } else {
            std::fprintf(stderr, "Unknown argument: %s\n", arg.c_str());
            return 2;
        }
    }
    if (plugin_path.empty()) {
        std::fprintf(stderr, "FAIL: --plugin PATH is required\n");
        return 2;
    }

#ifdef _WIN32
    CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED);
    HMODULE mod = LoadLibraryA(plugin_path.c_str());
    if (!mod) {
        std::fprintf(stderr, "FAIL: LoadLibraryA(%s) failed, err=%lu\n", plugin_path.c_str(), GetLastError());
        return 1;
    }
    using InitDllFn = bool (*)();
    using ExitDllFn = bool (*)();
    using GetFactoryFn = void* (*)();
    auto init_dll = reinterpret_cast<InitDllFn>(reinterpret_cast<void*>(GetProcAddress(mod, "InitDll")));
    auto exit_dll = reinterpret_cast<ExitDllFn>(reinterpret_cast<void*>(GetProcAddress(mod, "ExitDll")));
    auto get_factory = reinterpret_cast<GetFactoryFn>(reinterpret_cast<void*>(GetProcAddress(mod, "GetPluginFactory")));
    if (init_dll && !init_dll()) {
        std::fprintf(stderr, "FAIL: InitDll returned false\n");
        return 1;
    }
#else
    void* mod = dlopen(plugin_path.c_str(), RTLD_NOW | RTLD_LOCAL);
    if (!mod) {
        std::fprintf(stderr, "FAIL: dlopen(%s): %s\n", plugin_path.c_str(), dlerror());
        return 1;
    }
    using ModuleEntryFn = bool (*)(void*);
    using ModuleExitFn = bool (*)();
    using GetFactoryFn = void* (*)();
    auto mod_entry = reinterpret_cast<ModuleEntryFn>(dlsym(mod, "ModuleEntry"));
    auto mod_exit = reinterpret_cast<ModuleExitFn>(dlsym(mod, "ModuleExit"));
    auto get_factory = reinterpret_cast<GetFactoryFn>(dlsym(mod, "GetPluginFactory"));
    if (mod_entry && !mod_entry(mod)) {
        std::fprintf(stderr, "FAIL: ModuleEntry returned false\n");
        return 1;
    }
#endif
    if (!get_factory) {
        std::fprintf(stderr, "FAIL: GetPluginFactory symbol missing\n");
        return 1;
    }
    void* factory = get_factory();
    if (!factory) {
        std::fprintf(stderr, "FAIL: GetPluginFactory returned null\n");
        return 1;
    }
    auto* fv = *static_cast<vst3::IPluginFactoryVtbl**>(factory);
    vst3::PFactoryInfo finfo{};
    fv->getFactoryInfo(factory, &finfo);
    int32_t n_classes = fv->countClasses(factory);

    int chosen_idx = -1;
    vst3::PClassInfo chosen_info{};
    std::vector<vst3::PClassInfo> classes;
    for (int32_t i = 0; i < n_classes; ++i) {
        vst3::PClassInfo ci{};
        if (fv->getClassInfo(factory, i, &ci) == vst3::kResultOk) {
            classes.push_back(ci);
            if (chosen_idx < 0 && std::strcmp(ci.category, "Audio Module Class") == 0) {
                chosen_idx = i;
                chosen_info = ci;
            }
        }
    }
    if (chosen_idx < 0) {
        std::fprintf(stderr, "FAIL: no 'Audio Module Class' found in factory (%d classes)\n", n_classes);
        return 1;
    }

    void* component = nullptr;
    if (fv->createInstance(
            factory,
            reinterpret_cast<const char*>(chosen_info.cid),
            reinterpret_cast<const char*>(vst3::IID_IComponent.b),
            &component) != vst3::kResultOk || !component) {
        std::fprintf(stderr, "FAIL: createInstance(IComponent) failed\n");
        return 1;
    }
    auto* cv = *static_cast<vst3::IComponentVtbl**>(component);
    vst3::HostAppImpl host_app{&vst3::g_host_app_vtbl};
    if (cv->base.initialize(component, &host_app) != vst3::kResultOk) {
        std::fprintf(stderr, "FAIL: component->initialize failed\n");
        return 1;
    }

    // Wire IEditController (either single-component or split controller via getControllerClassId)
    void* controller = nullptr;
    bool split_controller = false;
    if (cv->base.base.queryInterface(component, vst3::IID_IEditController.b, &controller) != vst3::kResultOk || !controller) {
        vst3::TUID ctrl_cid{};
        if (cv->getControllerClassId(component, ctrl_cid) == vst3::kResultOk) {
            if (fv->createInstance(
                    factory,
                    reinterpret_cast<const char*>(ctrl_cid),
                    reinterpret_cast<const char*>(vst3::IID_IEditController.b),
                    &controller) == vst3::kResultOk && controller) {
                split_controller = true;
                auto* ev = *static_cast<vst3::IEditControllerVtbl**>(controller);
                ev->base.initialize(controller, &host_app);
            }
        }
    }

    vst3::ComponentHandlerImpl comp_handler{&vst3::g_handler_vtbl};
    int32_t param_count = 0;
    void* midi_mapping = nullptr;
    void* comp_cp = nullptr;
    void* ctrl_cp = nullptr;
    if (controller) {
        auto* ev = *static_cast<vst3::IEditControllerVtbl**>(controller);
        ev->setComponentHandler(controller, &comp_handler);
        param_count = ev->getParameterCount(controller);
        ev->base.base.queryInterface(controller, vst3::IID_IMidiMapping.b, &midi_mapping);
        if (split_controller) {
            cv->base.base.queryInterface(component, vst3::IID_IConnectionPoint.b, &comp_cp);
            ev->base.base.queryInterface(controller, vst3::IID_IConnectionPoint.b, &ctrl_cp);
            if (comp_cp && ctrl_cp) {
                (*static_cast<vst3::IConnectionPointVtbl**>(comp_cp))->connect(comp_cp, ctrl_cp);
                (*static_cast<vst3::IConnectionPointVtbl**>(ctrl_cp))->connect(ctrl_cp, comp_cp);
            }
        }
    }

    void* processor = nullptr;
    if (cv->base.base.queryInterface(component, vst3::IID_IAudioProcessor.b, &processor) != vst3::kResultOk || !processor) {
        std::fprintf(stderr, "FAIL: queryInterface(IAudioProcessor) failed\n");
        return 1;
    }
    auto* pv = *static_cast<vst3::IAudioProcessorVtbl**>(processor);

    const int32_t audio_in_buses = cv->getBusCount(component, vst3::kAudio, vst3::kInput);
    const int32_t audio_out_buses = cv->getBusCount(component, vst3::kAudio, vst3::kOutput);
    const int32_t event_in_buses = cv->getBusCount(component, vst3::kEvent, vst3::kInput);
    const int32_t event_out_buses = cv->getBusCount(component, vst3::kEvent, vst3::kOutput);

    // Load optional state chunk / .vstpreset
    bool state_loaded = false;
    bool state_was_vstpreset = false;
    if (!state_path.empty()) {
        auto raw = read_file_bytes(state_path);
        if (raw.empty()) {
            std::fprintf(stderr, "FAIL: could not read state file %s\n", state_path.c_str());
            return 1;
        }
        std::vector<uint8_t> comp_bytes, ctrl_bytes;
        parse_state_file(raw, comp_bytes, ctrl_bytes, state_was_vstpreset);
        if (!comp_bytes.empty()) {
            vst3::MemoryStream st{&vst3::g_stream_vtbl, comp_bytes, 0};
            if (cv->setState(component, &st) != vst3::kResultOk) {
                std::fprintf(stderr, "WARN: component->setState returned non-Ok\n");
            } else {
                state_loaded = true;
            }
            if (controller) {
                vst3::MemoryStream st2{&vst3::g_stream_vtbl, comp_bytes, 0};
                (*static_cast<vst3::IEditControllerVtbl**>(controller))->setComponentState(controller, &st2);
            }
        }
        if (controller && !ctrl_bytes.empty()) {
            vst3::MemoryStream stc{&vst3::g_stream_vtbl, ctrl_bytes, 0};
            (*static_cast<vst3::IEditControllerVtbl**>(controller))->setState(controller, &stc);
        }
        if (load_wait_ms > 0) {
            std::this_thread::sleep_for(std::chrono::milliseconds(load_wait_ms));
        }
    }

    // Configure deterministic offline processing
    int32_t process_mode = (process_mode_str == "realtime") ? vst3::kRealtime : vst3::kOffline;
    vst3::ProcessSetup setup{process_mode, vst3::kSample32, block_size, sample_rate};
    vst3::tresult setup_rc = pv->setupProcessing(processor, &setup);
    if (setup_rc != vst3::kResultOk && process_mode == vst3::kOffline) {
        // Fallback check: report clearly if plugin rejected kOffline
        std::fprintf(stderr, "WARN: setupProcessing(kOffline) returned %d, retrying kRealtime\n", setup_rc);
        process_mode = vst3::kRealtime;
        setup.processMode = process_mode;
        setup_rc = pv->setupProcessing(processor, &setup);
    }
    if (setup_rc != vst3::kResultOk) {
        std::fprintf(stderr, "FAIL: setupProcessing failed (%d)\n", setup_rc);
        return 1;
    }

    // Activate buses
    std::vector<std::vector<std::vector<float>>> in_pcm(static_cast<size_t>(std::max(0, audio_in_buses)));
    std::vector<std::vector<float*>> in_ptrs(static_cast<size_t>(std::max(0, audio_in_buses)));
    std::vector<vst3::AudioBusBuffers> in_buses(static_cast<size_t>(std::max(0, audio_in_buses)));
    for (int32_t b = 0; b < audio_in_buses; ++b) {
        vst3::BusInfo bi{};
        cv->getBusInfo(component, vst3::kAudio, vst3::kInput, b, &bi);
        in_pcm[b].assign(static_cast<size_t>(bi.channelCount), std::vector<float>(static_cast<size_t>(block_size), 0.0f));
        for (auto& ch : in_pcm[b]) in_ptrs[b].push_back(ch.data());
        in_buses[b] = {bi.channelCount, 0, {in_ptrs[b].data()}};
        cv->activateBus(component, vst3::kAudio, vst3::kInput, b, b == 0 ? 1 : 0);
    }

    std::vector<std::vector<std::vector<float>>> out_pcm(static_cast<size_t>(std::max(0, audio_out_buses)));
    std::vector<std::vector<float*>> out_ptrs(static_cast<size_t>(std::max(0, audio_out_buses)));
    std::vector<vst3::AudioBusBuffers> out_buses(static_cast<size_t>(std::max(0, audio_out_buses)));
    for (int32_t b = 0; b < audio_out_buses; ++b) {
        vst3::BusInfo bi{};
        cv->getBusInfo(component, vst3::kAudio, vst3::kOutput, b, &bi);
        out_pcm[b].assign(static_cast<size_t>(bi.channelCount), std::vector<float>(static_cast<size_t>(block_size), 0.0f));
        for (auto& ch : out_pcm[b]) out_ptrs[b].push_back(ch.data());
        out_buses[b] = {bi.channelCount, 0, {out_ptrs[b].data()}};
        cv->activateBus(component, vst3::kAudio, vst3::kOutput, b, b == 0 ? 1 : 0);
    }
    for (int32_t b = 0; b < event_in_buses; ++b) {
        cv->activateBus(component, vst3::kEvent, vst3::kInput, b, b == 0 ? 1 : 0);
    }
    for (int32_t b = 0; b < event_out_buses; ++b) {
        cv->activateBus(component, vst3::kEvent, vst3::kOutput, b, b == 0 ? 1 : 0);
    }

    uint32_t latency_samples = pv->getLatencySamples(processor);

    // Optional Win32 GUI view capture / interactive bootstrap
    bool screenshot_ok = false;
    int view_w = 0, view_h = 0;
#ifdef _WIN32
    if ((!screenshot_path.empty() || gui_bootstrap_sec > 0) && controller) {
        auto* ev = *static_cast<vst3::IEditControllerVtbl**>(controller);
        void* view = ev->createView(controller, "editor");
        if (view) {
            auto* vv = *static_cast<vst3::IPlugViewVtbl**>(view);
            vst3::ViewRect rect{0, 0, 800, 600};
            vv->getSize(view, &rect);
            view_w = std::max(1, rect.right - rect.left);
            view_h = std::max(1, rect.bottom - rect.top);
            WNDCLASSA wc{};
            wc.lpfnWndProc = DefWindowProcA;
            wc.hInstance = GetModuleHandleA(nullptr);
            wc.lpszClassName = "KontraVst3OracleHostWnd";
            RegisterClassA(&wc);
            DWORD style = (gui_bootstrap_sec > 0) ? (WS_OVERLAPPEDWINDOW | WS_VISIBLE) : (WS_POPUP | WS_VISIBLE);
            HWND hwnd = CreateWindowExA(0, wc.lpszClassName, chosen_info.name, style, 0, 0, view_w, view_h, nullptr, nullptr, wc.hInstance, nullptr);
            if (hwnd) {
                vst3::PlugFrameImpl frame{&vst3::g_plug_frame_vtbl, hwnd};
                vv->setFrame(view, &frame);
                if (vv->attached(view, hwnd, "HWND") == vst3::kResultOk) {
                    ShowWindow(hwnd, SW_SHOW);
                    UpdateWindow(hwnd);
                    int total_ms = std::max(gui_wait_ms, gui_bootstrap_sec * 1000);
                    auto deadline = std::chrono::steady_clock::now() + std::chrono::milliseconds(total_ms);
                    while (std::chrono::steady_clock::now() < deadline) {
                        MSG msg;
                        while (PeekMessageA(&msg, nullptr, 0, 0, PM_REMOVE)) {
                            TranslateMessage(&msg);
                            DispatchMessageA(&msg);
                        }
                        std::this_thread::sleep_for(std::chrono::milliseconds(16));
                    }
                    vv->getSize(view, &rect);
                    view_w = std::max(1, rect.right - rect.left);
                    view_h = std::max(1, rect.bottom - rect.top);
                    if (!screenshot_path.empty()) {
                        screenshot_ok = save_hwnd_bmp(hwnd, view_w, view_h, screenshot_path);
                    }
                    vv->removed(view);
                }
                DestroyWindow(hwnd);
            }
            vv->base.release(view);
        }
    }
#endif

    // Optional state dump (e.g. after GUI bootstrap or probe)
    bool state_dumped = false;
    if (!dump_state_path.empty()) {
        vst3::MemoryStream st{&vst3::g_stream_vtbl, {}, 0};
        if (cv->getState(component, &st) == vst3::kResultOk && !st.bytes.empty()) {
            state_dumped = write_file_bytes(dump_state_path, st.bytes);
        }
    }

    // Audio rendering pass (unless --probe-only)
    int64_t total_frames = 0;
    double peak_abs = 0.0;
    double sum_sq_l = 0.0, sum_sq_r = 0.0;
    bool finite_ok = true;
    int process_blocks = 0;
    std::vector<RecordedMidiOut> midi_out;

    if (!probe_only) {
        cv->setActive(component, 1);
        pv->setProcessing(processor, 1);

        std::vector<ScheduledEvent> sched;
        if (!events_path.empty()) {
            sched = load_events(events_path);
        }
        // Cache IMidiMapping lookups: (channel << 8 | ctrl) -> ParamID
        std::unordered_map<int, std::pair<bool, vst3::ParamID>> cc_map;
        auto lookup_midi_param = [&](int channel, int16_t ctrl) -> std::pair<bool, vst3::ParamID> {
            int key = (channel << 9) | (ctrl & 0x1FF);
            auto it = cc_map.find(key);
            if (it != cc_map.end()) return it->second;
            vst3::ParamID pid = 0;
            bool ok = false;
            if (midi_mapping) {
                auto* mv = *static_cast<vst3::IMidiMappingVtbl**>(midi_mapping);
                ok = (mv->getMidiControllerAssignment(midi_mapping, 0, static_cast<int16_t>(channel), ctrl, &pid) == vst3::kResultOk);
            }
            cc_map[key] = {ok, pid};
            return {ok, pid};
        };

        vst3::EventListImpl in_events{&vst3::g_event_list_vtbl, {}};
        vst3::EventListImpl out_events{&vst3::g_event_list_vtbl, {}};
        vst3::ParamChangesImpl in_params{&vst3::g_param_changes_vtbl, {}};
        vst3::ParamChangesImpl out_params{&vst3::g_param_changes_vtbl, {}};

        vst3::ProcessContext ctx{};
        ctx.state = vst3::kPlaying | vst3::kContTimeValid | vst3::kProjectTimeMusicValid |
                    vst3::kBarPositionValid | vst3::kTempoValid | vst3::kTimeSigValid;
        ctx.sampleRate = sample_rate;
        ctx.tempo = 120.0;
        ctx.timeSigNumerator = 4;
        ctx.timeSigDenominator = 4;

        vst3::ProcessData data{};
        data.processMode = process_mode;
        data.symbolicSampleSize = vst3::kSample32;
        data.numSamples = block_size;
        data.numInputs = audio_in_buses;
        data.numOutputs = audio_out_buses;
        data.inputs = in_buses.empty() ? nullptr : in_buses.data();
        data.outputs = out_buses.empty() ? nullptr : out_buses.data();
        data.inputParameterChanges = &in_params;
        data.outputParameterChanges = &out_params;
        data.inputEvents = &in_events;
        data.outputEvents = &out_events;
        data.processContext = &ctx;

        // Warmup silent blocks (not written to WAV)
        for (int w = 0; w < warmup_blocks; ++w) {
            for (auto& bus : out_pcm) for (auto& ch : bus) std::fill(ch.begin(), ch.end(), 0.0f);
            in_events.events.clear();
            out_events.events.clear();
            in_params.clear();
            out_params.clear();
            pv->process(processor, &data);
        }

        total_frames = static_cast<int64_t>(std::llround(duration_s * sample_rate));
        std::vector<float> interleaved;
        interleaved.reserve(static_cast<size_t>(total_frames) * 2);

        size_t ev_cursor = 0;
        std::unordered_map<int, int> active_note_ids;  // (ch << 8 | pitch) -> noteId

        for (int64_t pos = 0; pos < total_frames; pos += block_size) {
            int n = static_cast<int>(std::min<int64_t>(block_size, total_frames - pos));
            data.numSamples = n;
            ctx.projectTimeSamples = pos;
            ctx.continousTimeSamples = pos;
            ctx.projectTimeMusic = (static_cast<double>(pos) / sample_rate) * (ctx.tempo / 60.0);
            ctx.barPositionMusic = std::floor(ctx.projectTimeMusic / 4.0) * 4.0;

            for (auto& bus : out_pcm) for (auto& ch : bus) std::fill(ch.begin(), ch.begin() + n, 0.0f);
            in_events.events.clear();
            out_events.events.clear();
            in_params.clear();
            out_params.clear();

            while (ev_cursor < sched.size() && sched[ev_cursor].sample < pos + n) {
                const auto& se = sched[ev_cursor++];
                int32_t off = static_cast<int32_t>(std::max<int64_t>(0, se.sample - pos));
                if (se.kind == "note_on") {
                    vst3::Event e{};
                    e.sampleOffset = off;
                    e.type = vst3::kNoteOnEvent;
                    e.noteOn.channel = static_cast<int16_t>(se.channel);
                    e.noteOn.pitch = static_cast<int16_t>(se.a);
                    e.noteOn.tuning = se.tuning;
                    e.noteOn.velocity = static_cast<float>(std::clamp(se.b / 127.0, 0.0, 1.0));
                    e.noteOn.length = 0;
                    e.noteOn.noteId = se.note_id;
                    active_note_ids[(se.channel << 8) | (se.a & 0xFF)] = se.note_id;
                    in_events.events.push_back(e);
                } else if (se.kind == "note_off") {
                    vst3::Event e{};
                    e.sampleOffset = off;
                    e.type = vst3::kNoteOffEvent;
                    e.noteOff.channel = static_cast<int16_t>(se.channel);
                    e.noteOff.pitch = static_cast<int16_t>(se.a);
                    e.noteOff.velocity = static_cast<float>(std::clamp(se.b / 127.0, 0.0, 1.0));
                    int nid = se.note_id;
                    if (nid < 0) {
                        auto it = active_note_ids.find((se.channel << 8) | (se.a & 0xFF));
                        if (it != active_note_ids.end()) nid = it->second;
                    }
                    e.noteOff.noteId = nid;
                    e.noteOff.tuning = 0.0f;
                    in_events.events.push_back(e);
                } else if (se.kind == "cc") {
                    auto [ok, pid] = lookup_midi_param(se.channel, static_cast<int16_t>(se.a));
                    if (ok) {
                        in_params.push(pid, off, std::clamp(se.b / 127.0, 0.0, 1.0));
                    }
                } else if (se.kind == "pitch_bend") {
                    auto [ok, pid] = lookup_midi_param(se.channel, vst3::kPitchBend);
                    if (ok) {
                        in_params.push(pid, off, std::clamp(se.b / 16383.0, 0.0, 1.0));
                    }
                } else if (se.kind == "aftertouch") {
                    auto [ok, pid] = lookup_midi_param(se.channel, vst3::kAfterTouch);
                    if (ok) {
                        in_params.push(pid, off, std::clamp(se.b / 127.0, 0.0, 1.0));
                    }
                } else if (se.kind == "param") {
                    in_params.push(static_cast<vst3::ParamID>(se.a), off, std::clamp(se.b, 0.0, 1.0));
                }
            }

            if (pv->process(processor, &data) != vst3::kResultOk) {
                std::fprintf(stderr, "FAIL: process() failed at sample %lld\n", static_cast<long long>(pos));
                break;
            }
            ++process_blocks;

            for (const auto& oe : out_events.events) {
                if (oe.type == vst3::kNoteOnEvent) {
                    midi_out.push_back({pos + oe.sampleOffset, oe.noteOn.channel, "note_on", oe.noteOn.pitch,
                                        static_cast<int>(std::lround(oe.noteOn.velocity * 127.0f))});
                } else if (oe.type == vst3::kNoteOffEvent) {
                    midi_out.push_back({pos + oe.sampleOffset, oe.noteOff.channel, "note_off", oe.noteOff.pitch,
                                        static_cast<int>(std::lround(oe.noteOff.velocity * 127.0f))});
                } else if (oe.type == vst3::kLegacyMIDICCOutEvent) {
                    midi_out.push_back({pos + oe.sampleOffset, oe.midiCCOut.channel, "cc", oe.midiCCOut.controlNumber,
                                        static_cast<int>(static_cast<uint8_t>(oe.midiCCOut.value))});
                }
            }

            const float* ch_l = (!out_pcm.empty() && !out_pcm[0].empty()) ? out_pcm[0][0].data() : nullptr;
            const float* ch_r = (!out_pcm.empty() && out_pcm[0].size() > 1) ? out_pcm[0][1].data() : ch_l;
            for (int s = 0; s < n; ++s) {
                float l = ch_l ? ch_l[s] : 0.0f;
                float r = ch_r ? ch_r[s] : 0.0f;
                if (!std::isfinite(l) || !std::isfinite(r)) finite_ok = false;
                peak_abs = std::max(peak_abs, std::max<double>(std::abs(l), std::abs(r)));
                sum_sq_l += double(l) * double(l);
                sum_sq_r += double(r) * double(r);
                interleaved.push_back(l);
                interleaved.push_back(r);
            }
        }

        if (!out_wav.empty()) {
            if (!write_wav_f32(out_wav, interleaved, static_cast<uint32_t>(sample_rate))) {
                std::fprintf(stderr, "FAIL: could not write WAV %s\n", out_wav.c_str());
                return 1;
            }
        }
        if (!out_midi.empty()) {
            std::ofstream mf(out_midi);
            mf << "{\"events\":[\n";
            for (size_t i = 0; i < midi_out.size(); ++i) {
                const auto& m = midi_out[i];
                mf << "  {\"sample_offset\":" << m.sample_offset << ",\"channel\":" << m.channel
                   << ",\"kind\":\"" << m.kind << "\",\"note\":" << m.note << ",\"value\":" << m.value << "}"
                   << (i + 1 < midi_out.size() ? "," : "") << "\n";
            }
            mf << "]}\n";
        }

        pv->setProcessing(processor, 0);
        cv->setActive(component, 0);
    }

    // Build JSON report
    double rms_l = total_frames > 0 ? std::sqrt(sum_sq_l / double(total_frames)) : 0.0;
    double rms_r = total_frames > 0 ? std::sqrt(sum_sq_r / double(total_frames)) : 0.0;
    std::ostringstream js;
    js << "{\n"
       << "  \"plugin\": \"" << json_escape(plugin_path) << "\",\n"
       << "  \"vendor\": \"" << json_escape(finfo.vendor) << "\",\n"
       << "  \"component_name\": \"" << json_escape(chosen_info.name) << "\",\n"
       << "  \"component_cid\": \"" << vst3::uid_hex(chosen_info.cid) << "\",\n"
       << "  \"class_count\": " << classes.size() << ",\n"
       << "  \"audio_in_buses\": " << audio_in_buses << ",\n"
       << "  \"audio_out_buses\": " << audio_out_buses << ",\n"
       << "  \"event_in_buses\": " << event_in_buses << ",\n"
       << "  \"event_out_buses\": " << event_out_buses << ",\n"
       << "  \"param_count\": " << param_count << ",\n"
       << "  \"has_midi_mapping\": " << (midi_mapping ? "true" : "false") << ",\n"
       << "  \"process_mode\": \"" << (process_mode == vst3::kOffline ? "offline" : "realtime") << "\",\n"
       << "  \"sample_rate\": " << sample_rate << ",\n"
       << "  \"block_size\": " << block_size << ",\n"
       << "  \"latency_samples\": " << latency_samples << ",\n"
       << "  \"state_loaded\": " << (state_loaded ? "true" : "false") << ",\n"
       << "  \"state_was_vstpreset\": " << (state_was_vstpreset ? "true" : "false") << ",\n"
       << "  \"state_dumped\": " << (state_dumped ? "true" : "false") << ",\n"
       << "  \"screenshot_ok\": " << (screenshot_ok ? "true" : "false") << ",\n"
       << "  \"view_size\": [" << view_w << ", " << view_h << "],\n"
       << "  \"probe_only\": " << (probe_only ? "true" : "false") << ",\n"
       << "  \"frames_rendered\": " << total_frames << ",\n"
       << "  \"blocks_processed\": " << process_blocks << ",\n"
       << "  \"finite\": " << (finite_ok ? "true" : "false") << ",\n"
       << "  \"peak\": " << peak_abs << ",\n"
       << "  \"rms_l\": " << rms_l << ",\n"
       << "  \"rms_r\": " << rms_r << ",\n"
       << "  \"midi_out_count\": " << midi_out.size() << "\n"
       << "}\n";

    std::string report = js.str();
    if (!out_json.empty()) {
        std::ofstream jf(out_json);
        jf << report;
    } else {
        std::cout << report;
    }

    // Teardown
    if (comp_cp && ctrl_cp) {
        (*static_cast<vst3::IConnectionPointVtbl**>(comp_cp))->disconnect(comp_cp, ctrl_cp);
        (*static_cast<vst3::IConnectionPointVtbl**>(ctrl_cp))->disconnect(ctrl_cp, comp_cp);
    }
    if (comp_cp) (*static_cast<vst3::FUnknownVtbl**>(comp_cp))->release(comp_cp);
    if (ctrl_cp) (*static_cast<vst3::FUnknownVtbl**>(ctrl_cp))->release(ctrl_cp);
    if (midi_mapping) (*static_cast<vst3::FUnknownVtbl**>(midi_mapping))->release(midi_mapping);
    if (controller) {
        if (split_controller) {
            (*static_cast<vst3::IEditControllerVtbl**>(controller))->base.terminate(controller);
        }
        (*static_cast<vst3::FUnknownVtbl**>(controller))->release(controller);
    }
    pv->base.release(processor);
    cv->base.terminate(component);
    cv->base.base.release(component);
    fv->base.release(factory);

#ifdef _WIN32
    if (exit_dll) exit_dll();
    FreeLibrary(mod);
    CoUninitialize();
#else
    if (mod_exit) mod_exit();
    dlclose(mod);
#endif
    return finite_ok ? 0 : 1;
}
