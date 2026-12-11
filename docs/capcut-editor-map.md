# CapCut editor implementation map for Rustcut

This document converts static reverse-engineering evidence into an implementable editor architecture. It is not a copy of proprietary code; it is a structural compatibility/parity map.

## Evidence base

The strongest evidence is the direct DEX/native binding inventory in `yakushevhk/REA`:

- 58,805 Java `native` declarations.
- `libmiddle-bridge.so` exposes 50,147 direct `Java_...` symbols.
- SWIG modules expose the editor object graph even where Java/Kotlin application classes are obfuscated or anti-decompiled.
- `LyraServer`/`LyraSession` show how the application owns native editor sessions.

## CapCut separation of concerns

CapCut does not implement editing primarily in Android UI code. The editor is a native object database plus evaluation/render engine.

```text
Android/UI orchestration
  activities, view models, panels, entitlement gates, telemetry, file paths
        |
        v
ISession / LyraSession
  session id ownership, draft access, sync/async native invocation
        |
        v
SWIG object model
  Draft, Track, Segment, Material, Keyframe, ExportConfig, request/response structs
        |
        v
middlebridge/LVVE native engine
  draft transaction evaluation, render index, composition, effects, playback, export
```

The Java layer often passes numeric native pointers through SWIG classes. Therefore the stable architectural evidence is the object model and transaction boundary, not the Kotlin view controllers.

## Draft/document model

`DraftModuleJNI` exposes these draft properties:

- identity/storage: `path`, `name`, `version`, `new_version`, `draft_type`, `source`, `platform`, `last_modified_platform`, `create_time`, `update_time`
- presentation: `duration`, `fps`, `canvas_config`, `canvas_scale`, `color_space`, `cover`, `cover_enable`, `retouch_cover`, `static_cover_image_path`
- structure: `tracks`, `relationships`, `group_container`, `sub_draft_stack`, `time_mark`, `lyrics_effects`
- execution/render optimization: `all_executable_nodes`, `removed_executable_nodes`, `updated_executable_nodes`, `render_index_track_mode_on`, `free_render_index_mode_on`, `mixed_track_mode_on`
- metadata/extensions: `config`, `extra_info`, `function_assistant_info`, `smart_ads_info`, `uneven_animation_template_info`
- dirty state/history: `reorganizeDirtyStates`, `resetIsDirty`, `deepCopy`

Rustcut consequence: `Project` must become a document database, not only a list of clips. Tracks and clips need stable IDs, dependency relationships, dirty-node tracking, compound/subdocuments, render-cache identity, and deep-copy snapshots.

## Draft transaction model

`DraftBaseStructModuleJNI` exposes request/response transaction fields:

### Request fields

- `api_type`, `api_start_time`, `old_action_name`
- `commit_immediately`
- `batch_undo_redo_group_id`
- `linkageStrategy`, `pendingStrategy`
- `go_on_sub_draft`, `sub_draft`
- `not_run_on_ui_thread`
- `skip_join_process`, `skip_notify_attach_protocol`
- `extra_params`

### Response fields

- `result`, `stage`
- `changed_nodes`
- `canUndo`, `canRedo`, history-change flag
- preview-mode flag
- notify-all / result-ignore flags

Rustcut consequence: editing operations should be transactions with:

```rust
struct EditTransaction {
    operations: Vec<EditOperation>,
    grouping: Option<UndoGroupId>,
    linkage: LinkageStrategy,
    execution: ExecutionMode,
    target: DocumentPath,
    metadata: TransactionMetadata,
}

struct EditTransactionResult {
    changed_nodes: Vec<NodeId>,
    undo_state: UndoState,
    notifications: NotificationPlan,
    diagnostics: Vec<EditDiagnostic>,
}
```

Snapshot undo is enough for the first slice but is not sufficient for a full editor. The next core iteration should model inverse operations, grouping, dependent-node invalidation, and transaction results explicitly.

## Video segment model

`SegmentVideoModuleJNI` exposes a very large segment feature surface. Core groups:

### Time/source

- `sourceTimeRange`
- `speed`
- `reverse`
- `isLoop`
- `rawSegmentId`
- source-neighbour flags

### Transform/layout

- `clip`, `crop`, `cropRatio`, `cropScale`, `uniformScale`
- `cornerPin`
- `alpha`
- `mixMode`
- `background`, `editingBackground`
- `radius`, `stroke`, `shadow`

### Animation/keyframes

- `anim`, `animations`
- `keyframes`

### Video effects/adjustment

- `adjust`, `filter`, `videoEffects`, `pluginEffects`
- `materialColor`
- `smartCrop`, `smartRelight`
- `realtimeDenoise`
- HDR/HDR-vivid settings

### Mask/matting/tracking

- `videoMask`, `enableVideoMask`, mask shadow/stroke
- `matting`, `aiMatting`, `greenScreen`, `chroma`
- `videoTracking`, `surfaceTrackings`

### Beauty/body/face/AI

- `beauty`, manual beautys, makeup root, reshape
- `stretchLeg`
- `figures`
- digital-human fields
- smart motion/manual deformation
- cartoon and related algorithm parameters

### Audio embedded in video segments

- `audioFade`, `audioPanning`, `audioPitchShift`, `audioTrackIndex`
- `intensifiesAudio`, `lastNonzeroVolume`, `loudness`
- `soundChannelMapping`
- vocal beautify/separation fields

### Relations/placeholders/metadata

- `material`, `materialDraft`
- `groupId`
- `transition`
- `isPlaceholder`, `placeholderInfo`
- `renderIndex`, `metaType`, `nodeName`

Rustcut consequence: clip data must separate:

1. source reference and time mapping
2. layout/transform
3. compositing/blending
4. animation properties
5. effect stack
6. mask/matting/tracking stack
7. embedded audio controls
8. render-cache metadata

A single flat `Clip` cannot reach parity. The initial model already anticipates this split but needs nested structs instead of flat fields.

## Keyframe property model

`KeyframeVideoModuleJNI` exposes per-keyframe properties for:

- geometry: `position`, `scale`, `rotation`, `graph`, `maskConfig`
- opacity/audio: `alpha`, `volume`, `lastVolume`, `fadeValue`
- color correction: brightness, contrast, saturation, natural saturation, temperature, tone, highlight, shadow, white, black, fade, sharpen, dehaze, vignetting, particle, LUT/filter values
- advanced color: color correct, color levels, color match, color soften, log/primary color wheels, skin tone, smart color adjust
- light/backlight/restore detail
- chroma intensity/shadow
- body figure zoom/stretch/slim
- generic `effectAdjustParam1..3`

Rustcut consequence: keyframes must be property-specific typed curves, not only scalar `f64` tracks. Long-term model:

```rust
enum AnimatedProperty {
    Scalar(ScalarProperty),
    Vec2(Vec2Property),
    Vec3(Vec3Property),
    Color(ColorProperty),
    MaskPath(MaskPathProperty),
    EffectParameter { effect: EffectId, parameter: String },
}
```

The current scalar evaluator is a foundation, not final parity.

## Video material/source model

`VideoParamModuleJNI` fields show source media bookkeeping:

- media identity: local/material/origin material ids, material name/url, payload id, template/category/team ids
- file paths: `path`, `media_path`, `reverse_path`, live-photo cover path
- timing: `start_time`, `source_start_time`, `duration`, `source_duration`, `time_marks`
- source attributes: source type/platform, size, has audio, loop, copyright, AI-generated flags
- edit metadata: segment id/color tag/source, smart-match info, local material provenance

Rustcut consequence: the asset registry is a first-class subsystem. It needs content-derived identity, source metadata, generated derivative assets (reverse/proxy/cache), provenance, and remote/local material mapping.

## Timeline/multi-draft model

`GetAllTimelinesModuleJNI` returns `TimelineData` with:

- `id`, `tid`, `projectId`, `name`, `draft`

`DraftTransformModuleJNI` supports version transformation and Lua-scripted migration/downgrade tasks.

Rustcut consequence: projects should support multiple named timelines and versioned migrations. Document schemas need explicit migration hooks rather than ad-hoc JSON compatibility hacks.

## Export model

`ExportStartModuleJNI` exposes request/response structs:

### Export request

- `config`
- `output`
- `usage_type`

### Export response/callback

- callback type
- progress
- offset/size
- success/isFinish
- error and structured error info (`type`, `sub_type`, `process`, `msg`)

`MuxerExportAudioModuleJNI` exposes a separate audio export path:

- videos/audios info
- bit rate, channels, sample rate
- export audio config
- origin audio/PCM paths
- push-audio callback pointer
- progress/success/error response

`ExportConfig` SWIG setters cover bitrate, codec, compile JSON, CRF, start/end time, fps, GOP size, hardware encode, maxrate, preset, profile, watermark config/list, and template-publish software-encode optimization.

Rustcut consequence: export must be a job API with structured progress/error events, cancellation, output abstraction, independent audio pipeline, and encoder config separate from project data.

Target trait shape:

```rust
trait ExportBackend {
    fn export(
        &mut self,
        project: &Project,
        config: &ExportConfig,
        events: ExportEventSink,
        cancel: CancellationToken,
    ) -> Result<ExportArtifact, ExportError>;
}

enum ExportEvent {
    Started { total_frames: u64 },
    Progress { frame: u64, seconds: f64, ratio: f64 },
    Warning(ExportWarning),
    Finished { bytes: u64 },
    Failed(StructuredExportError),
}
```

## Render-cache/execution insight

CapCut tracks executable nodes and render-index modes. This implies the engine does not recompute the whole document naively: it maintains a graph of executable units, dirty state, and render ordering/cache behavior.

Rustcut consequence: even before GPU work, represent evaluation as nodes:

```text
SourceNode -> TimeMapNode -> DecodeNode -> TransformNode -> EffectChainNode
           -> MaskNode -> BlendNode -> TrackCompositeNode -> OutputNode
```

Each node needs content-hash/cache-key inputs. Dirty transactions can then invalidate only dependent nodes. This is required for interactive playback performance.

## Immediate implementation tickets

1. Replace flat seconds with rational time internally while keeping JSON compatibility.
2. Split `Clip` into `SourceRef`, `TimeMap`, `Layout`, `Composite`, `AudioControls`, `EffectStack`, and `RenderMetadata`.
3. Introduce stable `NodeId`/`TrackId`/`ClipId` newtypes.
4. Introduce `EditTransaction` and `EditTransactionResult`; keep snapshot undo as fallback.
5. Implement multi-track compositing in a CPU reference renderer before optimizing GPU.
6. Implement typed keyframe properties and vector values.
7. Implement asset probing/cache registry through ffprobe first, then a Rust media abstraction.
8. Implement export job events/cancellation in the FFmpeg backend.
9. Implement text/sticker layers with explicit font/vector rasterization, not fragile FFmpeg-only composition.
10. Implement effect-graph cache keys and incremental invalidation.

## Clean-room boundary

The map uses object/function names and behavioral evidence to understand architecture. Rustcut must implement original data structures, algorithms, and UI. No proprietary ByteDance source, assets, keys, telemetry, account enforcement, or server behavior belongs in the editor.
