//! The command engine: every edit to a project is a `Command`.
//!
//! Commands are the single mutation path for the project model. They are
//! validated before application (overlaps, missing assets, invalid ranges
//! are rejected with a readable error), recorded for undo/redo, and
//! serializable — the control channel, the UI and tests all go through
//! the same `apply` entry point, which guarantees the model can never be
//! mutated into an invalid state bypassing validation.

use serde::{Deserialize, Serialize};
use crate::model::{
    BlendMode, Clip, Crop, Effect, KeyframeTrack, Marker, Mask, Project, TextStyle, Track,
    Transform, Transition, ValidationError,
};
use thiserror::Error;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ClipAnimationPreset {
    FadeIn,
    FadeOut,
    ZoomIn,
    ZoomOut,
    SlideInLeft,
    SlideInRight,
    SlideOutLeft,
    SlideOutRight,
    RotateIn,
    RotateOut,
    Spin,
    BounceIn,
    Shake,
    KenBurns,
    Typewriter,
    FadeUp,
}

impl ClipAnimationPreset {
    pub fn from_name(name: &str) -> Option<Self> {
        serde_json::from_value(serde_json::Value::String(name.to_string())).ok()
    }
}

/// A single validated, undoable edit to the project.
///
/// Variants are grouped by what they act on: media pool, tracks, clips,
/// clip content (text/effects/masks/keyframes), structure (split, trim,
/// speed), markers and canvas/output settings. `Batch` applies several
/// commands atomically — one undo step — which is how multi-clip
/// operations (grouping, multicam slicing, paste) stay consistent.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone)]
pub enum Command {
    Batch {
        commands: Vec<Command>,
    },
    AddToMediaPool {
        asset: crate::model::AssetRef,
    },
    RemoveFromMediaPool {
        path: String,
    },
    SetClipGroup {
        clip_ids: Vec<String>,
        group_id: Option<String>,
    },
    AddTrack {
        track: Track,
        index: Option<usize>,
    },
    SetCanvas {
        width: u32,
        height: u32,
        background: String,
    },
    SetFrameRate {
        frame_rate: f64,
    },
    SetCoverTime {
        cover_time: Option<f64>,
    },
    SetMasterVolume {
        volume: f64,
    },
    SetMasterKeyframes {
        keyframes: Vec<crate::model::KeyframeTrack>,
    },
    SetAssetProxy {
        source_path: String,
        proxy_path: Option<String>,
    },
    RelinkAsset {
        old_path: String,
        new_path: String,
    },
    AddMarker {
        marker: Marker,
    },
    RemoveMarker {
        marker_id: String,
    },
    RenameTrack {
        track_id: String,
        name: String,
    },
    SetTrackHeight {
        track_id: String,
        height: f64,
    },
    SetTrackMuted {
        track_id: String,
        muted: bool,
    },
    SetTrackVisible {
        track_id: String,
        visible: bool,
    },
    SetTrackSolo {
        track_id: String,
        solo: bool,
    },
    SetTrackLocked {
        track_id: String,
        locked: bool,
    },
    SetTrackVolume {
        track_id: String,
        volume: f64,
    },
    SetTrackVolumeKeyframes {
        track_id: String,
        keyframes: Vec<crate::model::KeyframeTrack>,
    },
    SetTrackDucking {
        track_id: String,
        amount: f64,
    },
    MoveTrack {
        track_id: String,
        new_index: usize,
    },
    RemoveTrack {
        track_id: String,
    },
    DuplicateTrack {
        track_id: String,
        new_track_id: String,
    },
    AddClip {
        track_id: String,
        clip: Clip,
    },
    RemoveClip {
        clip_id: String,
    },
    DuplicateClip {
        clip_id: String,
    },
    RippleDeleteClip {
        clip_id: String,
    },
    CloseGap {
        track_id: String,
        at: f64,
    },
    RippleInsertTime {
        at: f64,
        duration: f64,
    },
    RippleShiftAfter {
        at: f64,
        delta: f64,
    },
    OverwriteRange {
        track_id: String,
        start: f64,
        end: f64,
    },
    SlipClip {
        clip_id: String,
        source_delta: f64,
    },
    RollEdit {
        clip_id: String,
        delta: f64,
    },
    SlideEdit {
        clip_id: String,
        delta: f64,
    },
    MoveClip {
        clip_id: String,
        target_track_id: String,
        new_start: f64,
    },
    TrimClip {
        clip_id: String,
        new_timeline_start: f64,
        new_end: f64,
    },
    SplitClip {
        clip_id: String,
        at: f64,
        left_id: String,
        right_id: String,
    },
    InsertFreezeFrame {
        clip_id: String,
        at: f64,
        duration: f64,
        image_path: String,
        freeze_id: String,
        left_id: String,
        right_id: String,
    },
    SetOpacity {
        clip_id: String,
        opacity: f64,
    },
    SetVolume {
        clip_id: String,
        volume: f64,
    },
    SetClipEnabled {
        clip_id: String,
        enabled: bool,
    },
    SetPan {
        clip_id: String,
        pan: f64,
    },
    SetClipColor {
        clip_id: String,
        color: Option<String>,
    },
    RenameClip {
        clip_id: String,
        name: String,
    },
    SetSpeed {
        clip_id: String,
        speed: f64,
    },
    SetSpeedPreserveSource {
        clip_id: String,
        speed: f64,
    },
    SetReverse {
        clip_id: String,
        reverse: bool,
    },
    SetMaintainPitch {
        clip_id: String,
        maintain_pitch: bool,
    },
    SetLoopSource {
        clip_id: String,
        loop_source: bool,
    },
    /// CapCut-style freeze frame: clip-local seconds at which the frame is
    /// captured; the whole clip then renders as that still, silent.
    SetFreezeFrame {
        clip_id: String,
        freeze_frame: Option<f64>,
    },
    ApplyClipAnimation {
        clip_id: String,
        preset: ClipAnimationPreset,
    },
    /// iMovie-style audio fade handles: writes a volume keyframe envelope
    /// 0 -> clip volume over `fade_in` seconds at the head and back to 0
    /// over `fade_out` seconds at the tail. Replaces the clip's volume
    /// keyframe track (undo restores it).
    ApplyAudioFades {
        clip_id: String,
        fade_in: f64,
        fade_out: f64,
    },
    SetOpticalFlow {
        clip_id: String,
        optical_flow: bool,
    },
    SetFitMode {
        clip_id: String,
        fit_mode: crate::model::FitMode,
    },
    SetTextContent {
        clip_id: String,
        text: String,
    },
    SetTextStyle {
        clip_id: String,
        style: TextStyle,
    },
    SetEffects {
        clip_id: String,
        effects: Vec<Effect>,
    },
    SetTransform {
        clip_id: String,
        transform: Transform,
    },
    SetBlendMode {
        clip_id: String,
        blend_mode: BlendMode,
    },
    SetCrop {
        clip_id: String,
        crop: Crop,
    },
    SetMask {
        clip_id: String,
        mask: Option<Mask>,
    },
    SetTransitionOut {
        clip_id: String,
        transition: Option<Transition>,
    },
    SetKeyframes {
        clip_id: String,
        keyframes: Vec<KeyframeTrack>,
    },
}

#[derive(Debug, Error)]
pub enum CommandError {
    #[error("track not found: {0}")]
    TrackNotFound(String),
    #[error("clip not found: {0}")]
    ClipNotFound(String),
    #[error("track is locked: {0}")]
    TrackLocked(String),
    #[error("invalid command: {0}")]
    Invalid(String),
    #[error("project validation failed: {0}")]
    Validation(#[from] ValidationError),
}

pub struct CommandEngine {
    project: Project,
    undo_stack: Vec<Project>,
    redo_stack: Vec<Project>,
    history_limit: usize,
    last_coalesce_key: Option<String>,
}

impl CommandEngine {
    pub fn new(project: Project) -> Self {
        Self {
            project,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            history_limit: 200,
            last_coalesce_key: None,
        }
    }

    pub fn project(&self) -> &Project {
        &self.project
    }

    pub fn project_mut_for_batch(&mut self) -> &mut Project {
        &mut self.project
    }

    /// Applies one edit transactionally: clone, mutate, validate, swap.
    ///
    /// Undo is whole-project snapshots rather than inverse operations —
    /// expensive in memory but categorically unable to drift out of sync
    /// with the edit semantics, which is what makes every one of the ~80
    /// command kinds undoable without writing ~80 inverse operations.
    /// Validation runs before the swap, so a malformed result rejects the
    /// edit instead of corrupting the project the user is looking at.
    pub fn execute(&mut self, command: Command) -> Result<(), CommandError> {
        let coalesce_key = command_coalesce_key(&command);
        let should_coalesce = coalesce_key.is_some() && coalesce_key == self.last_coalesce_key;
        let before = self.project.clone();
        let mut next = before.clone();
        apply(&mut next, command)?;
        // structural cascading: an edit that orphans a transition (clip
        // trimmed under its handle, neighbor deleted) removes the broken
        // transition in the same transaction rather than leaving render
        // graph input the pipeline would reject downstream
        strip_broken_transitions(&mut next, &before);
        next.validate_for_edit()?;
        self.project = next;
        if !should_coalesce {
            self.undo_stack.push(before);
            if self.undo_stack.len() > self.history_limit {
                self.undo_stack.remove(0);
            }
        }
        self.last_coalesce_key = coalesce_key;
        self.redo_stack.clear();
        Ok(())
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn undo(&mut self) -> bool {
        self.last_coalesce_key = None;
        if let Some(previous) = self.undo_stack.pop() {
            self.redo_stack
                .push(std::mem::replace(&mut self.project, previous));
            true
        } else {
            false
        }
    }

    pub fn redo(&mut self) -> bool {
        self.last_coalesce_key = None;
        if let Some(next) = self.redo_stack.pop() {
            self.undo_stack
                .push(std::mem::replace(&mut self.project, next));
            true
        } else {
            false
        }
    }
}

/// Drop transitions whose adjacency or duration constraints were broken by
/// an edit. NLE semantics: moving, trimming, or deleting clips breaks the
/// transitions touching the edit rather than rejecting the edit itself —
/// the same rule already applied by split/duplicate/ripple-insert. Undo
/// still restores the original transition because stripping happens on the
/// post-edit snapshot only.
fn strip_broken_transitions(project: &mut Project, before: &Project) {
    for track in &mut project.tracks {
        let ordered = track.ordered_clips();
        let mut broken = Vec::new();
        for (index, clip) in ordered.iter().enumerate() {
            let Some(transition) = &clip.transition_out else {
                continue;
            };
            // Only strip transitions the edit broke as a side effect. A
            // transition the command itself just created or modified must
            // still face validation so explicit mistakes (a transition onto
            // a non-adjacent clip) produce an error instead of a silent no-op.
            let preexisting = before
                .find_clip(&clip.id)
                .and_then(|(_, prior)| prior.transition_out.as_ref())
                .is_some_and(|prior| {
                    prior.id == transition.id
                        && prior.kind == transition.kind
                        && (prior.duration - transition.duration).abs() < 0.000_001
                });
            if !preexisting {
                continue;
            }
            let invalid = transition.id.trim().is_empty()
                || !transition.duration.is_finite()
                || transition.duration <= 0.0
                || match ordered.get(index + 1) {
                    None => true,
                    Some(next) => {
                        (clip.end() - next.timeline_start).abs() > 0.000_001
                            || transition.duration > clip.duration.min(next.duration)
                    }
                };
            if invalid {
                broken.push(clip.id.clone());
            }
        }
        if !broken.is_empty() {
            for clip in &mut track.clips {
                if broken.contains(&clip.id) {
                    clip.transition_out = None;
                }
            }
        }
    }
}

fn command_coalesce_key(command: &Command) -> Option<String> {
    match command {
        Command::SetOpacity { clip_id, .. } => Some(format!("clip-opacity:{clip_id}")),
        Command::SetVolume { clip_id, .. } => Some(format!("clip-volume:{clip_id}")),
        Command::SetPan { clip_id, .. } => Some(format!("clip-pan:{clip_id}")),
        Command::SetTransform { clip_id, .. } => Some(format!("clip-transform:{clip_id}")),
        Command::SetCrop { clip_id, .. } => Some(format!("clip-crop:{clip_id}")),
        Command::SetMask { clip_id, .. } => Some(format!("clip-mask:{clip_id}")),
        Command::SetKeyframes { clip_id, .. } => Some(format!("clip-keyframes:{clip_id}")),
        Command::SetTextContent { clip_id, .. } => Some(format!("clip-text:{clip_id}")),
        Command::RenameClip { clip_id, .. } => Some(format!("clip-name:{clip_id}")),
        Command::SetEffects { clip_id, .. } => Some(format!("clip-effects:{clip_id}")),
        Command::SetTrackVolume { track_id, .. } => Some(format!("track-volume:{track_id}")),
        Command::SetTrackVolumeKeyframes { track_id, .. } => {
            Some(format!("track-volume-keyframes:{track_id}"))
        }
        Command::SetTrackDucking { track_id, .. } => Some(format!("track-ducking:{track_id}")),
        Command::SetTrackHeight { track_id, .. } => Some(format!("track-height:{track_id}")),
        Command::RenameTrack { track_id, .. } => Some(format!("track-name:{track_id}")),
        Command::MoveClip { clip_id, .. } => Some(format!("clip-move:{clip_id}")),
        Command::TrimClip { clip_id, .. } => Some(format!("clip-trim:{clip_id}")),
        Command::SetMasterVolume { .. } => Some("master-volume".into()),
        Command::SetMasterKeyframes { .. } => Some("master-keyframes".into()),
        _ => None,
    }
}

fn apply(project: &mut Project, command: Command) -> Result<(), CommandError> {
    match command {
        Command::Batch { commands } => {
            for command in commands {
                apply(project, command.clone())?;
            }
        }
        Command::AddToMediaPool { asset } => {
            if !project.media_pool.iter().any(|existing| existing.path == asset.path) {
                project.media_pool.push(asset.clone());
            }
        }
        Command::RemoveFromMediaPool { path } => {
            project.media_pool.retain(|asset| asset.path != *path);
        }
        Command::SetClipGroup { clip_ids, group_id } => {
            for clip_id in &clip_ids {
                mutate_clip(project, clip_id, |clip| clip.group_id = group_id.clone())?;
            }
        }
        Command::SetCanvas {
            width,
            height,
            background,
        } => {
            project.canvas.width = width;
            project.canvas.height = height;
            project.canvas.background = background;
        }
        Command::SetFrameRate { frame_rate } => {
            project.frame_rate = frame_rate;
        }
        Command::SetCoverTime { cover_time } => {
            if let Some(time) = cover_time
                && (!time.is_finite() || time < 0.0)
            {
                return Err(CommandError::Invalid(
                    "cover time must be zero or positive".into(),
                ));
            }
            project.cover_time = cover_time;
        }
        Command::SetMasterVolume { volume } => {
            if !volume.is_finite() || !(0.0..=10.0).contains(&volume) {
                return Err(CommandError::Invalid(
                    "master volume must be between 0 and 10".into(),
                ));
            }
            project.master_volume = volume;
        }
        Command::SetMasterKeyframes { keyframes } => {
            project.master_keyframes = keyframes;
        }
        Command::SetAssetProxy {
            source_path,
            proxy_path,
        } => {
            for clip in project
                .tracks
                .iter_mut()
                .flat_map(|track| track.clips.iter_mut())
                .filter(|clip| clip.asset.path == source_path)
            {
                clip.asset.proxy_path = proxy_path.clone();
            }
        }
        Command::RelinkAsset { old_path, new_path } => {
            let mut changed = false;
            for track in &mut project.tracks {
                for clip in &mut track.clips {
                    if clip.asset.path == old_path {
                        clip.asset.path = new_path.clone();
                        clip.asset.proxy_path = None;
                        changed = true;
                    }
                }
            }
            if !changed {
                return Err(CommandError::Invalid(format!("asset not used: {old_path}")));
            }
        }
        Command::AddMarker { marker } => {
            project.markers.push(marker);
        }
        Command::RemoveMarker { marker_id } => {
            project.markers.retain(|marker| marker.id != marker_id);
        }
        Command::AddTrack { track, index } => {
            let position = index
                .unwrap_or(project.tracks.len())
                .min(project.tracks.len());
            project.tracks.insert(position, track.clone());
        }
        Command::RenameTrack { track_id, name } => {
            let track = project
                .track_mut(&track_id)
                .ok_or_else(|| CommandError::TrackNotFound(track_id.clone()))?;
            track.name = name;
        }
        Command::SetTrackHeight { track_id, height } => {
            if !height.is_finite() || !(28.0..=160.0).contains(&height) {
                return Err(CommandError::Invalid(
                    "track height must be between 28 and 160 px".into(),
                ));
            }
            let track = project
                .track_mut(&track_id)
                .ok_or_else(|| CommandError::TrackNotFound(track_id.clone()))?;
            track.height = height;
        }
        Command::SetTrackMuted { track_id, muted } => {
            let track = project
                .tracks
                .iter_mut()
                .find(|track| track.id == *track_id)
                .ok_or_else(|| CommandError::TrackNotFound(track_id.clone()))?;
            track.muted = muted;
        }
        Command::SetTrackVisible { track_id, visible } => {
            let track = project
                .tracks
                .iter_mut()
                .find(|track| track.id == *track_id)
                .ok_or_else(|| CommandError::TrackNotFound(track_id.clone()))?;
            track.visible = visible;
        }
        Command::RemoveTrack { track_id } => {
            let index = project
                .tracks
                .iter()
                .position(|track| track.id == track_id)
                .ok_or_else(|| CommandError::TrackNotFound(track_id.clone()))?;
            ensure_unlocked(track_id.clone(), project.tracks[index].locked)?;
            project.tracks.remove(index);
        }
        Command::MoveTrack {
            track_id,
            new_index,
        } => {
            let Some(old_index) = project.tracks.iter().position(|track| track.id == track_id)
            else {
                return Err(CommandError::ClipNotFound(track_id));
            };
            let track = project.tracks.remove(old_index);
            let index = new_index.min(project.tracks.len());
            project.tracks.insert(index, track);
        }
        Command::SetTrackVolume { track_id, volume } => {
            if !volume.is_finite() || !(0.0..=10.0).contains(&volume) {
                return Err(CommandError::Invalid(
                    "track volume must be between 0 and 10".into(),
                ));
            }
            let track = project
                .tracks
                .iter_mut()
                .find(|track| track.id == *track_id)
                .ok_or_else(|| CommandError::TrackNotFound(track_id.clone()))?;
            track.volume = volume;
        }
        Command::SetTrackVolumeKeyframes {
            track_id,
            keyframes,
        } => {
            let track = project
                .tracks
                .iter_mut()
                .find(|track| track.id == *track_id)
                .ok_or_else(|| CommandError::TrackNotFound(track_id.clone()))?;
            track.volume_keyframes = keyframes;
        }
        Command::SetTrackDucking { track_id, amount } => {
            if !amount.is_finite() || !(0.0..=1.0).contains(&amount) {
                return Err(CommandError::Invalid(
                    "ducking amount must be between 0 and 1".into(),
                ));
            }
            let track = project
                .tracks
                .iter_mut()
                .find(|track| track.id == *track_id)
                .ok_or_else(|| CommandError::TrackNotFound(track_id.clone()))?;
            track.ducking = amount;
        }
        Command::SetTrackSolo { track_id, solo } => {
            let track = project
                .tracks
                .iter_mut()
                .find(|track| track.id == *track_id)
                .ok_or_else(|| CommandError::TrackNotFound(track_id.clone()))?;
            track.solo = solo;
        }
        Command::SetTrackLocked { track_id, locked } => {
            let track = project
                .tracks
                .iter_mut()
                .find(|track| track.id == *track_id)
                .ok_or_else(|| CommandError::TrackNotFound(track_id.clone()))?;
            track.locked = locked;
        }
        Command::DuplicateTrack {
            track_id,
            new_track_id,
        } => {
            if project.tracks.iter().any(|track| track.id == new_track_id) {
                return Err(CommandError::Invalid(
                    "duplicate track id already used".into(),
                ));
            }
            let Some(source_index) = project.tracks.iter().position(|track| track.id == track_id)
            else {
                return Err(CommandError::TrackNotFound(track_id.clone()));
            };
            let mut duplicate = project.tracks[source_index].clone();
            duplicate.id = new_track_id;
            duplicate.name = format!("{} copy", duplicate.name);
            duplicate.locked = false;
            let suffix = duplicate.id.clone();
            for clip in &mut duplicate.clips {
                clip.id = format!("{}-{suffix}", clip.id);
                if project.find_clip(&clip.id).is_some() {
                    return Err(CommandError::Invalid("duplicated clip id collision".into()));
                }
            }
            project.tracks.insert(source_index + 1, duplicate);
        }
        Command::AddClip { track_id, clip } => {
            let track = project
                .track_mut(&track_id)
                .ok_or_else(|| CommandError::TrackNotFound(track_id.clone()))?;
            ensure_unlocked(track.id.clone(), track.locked)?;
            track.clips.push(clip);
        }
        Command::DuplicateClip { clip_id } => {
            let (track_index, source) = project
                .tracks
                .iter()
                .enumerate()
                .find_map(|(index, track)| {
                    track
                        .clips
                        .iter()
                        .find(|clip| clip.id == *clip_id)
                        .map(|clip| (index, clip.clone()))
                })
                .ok_or_else(|| CommandError::ClipNotFound(clip_id.clone()))?;
            if project.tracks[track_index].locked {
                return Err(CommandError::TrackLocked(
                    project.tracks[track_index].id.clone(),
                ));
            }
            let mut duplicate = source.clone();
            duplicate.id = unique_clip_id(project, &format!("{}-copy", source.id));
            if let Some(transition) = &mut duplicate.transition_out {
                transition.id = unique_transition_id(project, &transition.id);
            }
            duplicate.timeline_start =
                first_free_start(&project.tracks[track_index], source.end(), source.duration);
            let duplicate_end = duplicate.end();
            let has_adjacent_follower = project.tracks[track_index]
                .clips
                .iter()
                .any(|clip| (clip.timeline_start - duplicate_end).abs() < 0.000_001);
            if !has_adjacent_follower {
                duplicate.transition_out = None;
            }
            project.tracks[track_index].clips.push(duplicate);
        }
        Command::RemoveClip { clip_id } => {
            let mut found = false;
            for track in &mut project.tracks {
                if track.clips.iter().any(|clip| clip.id == clip_id) {
                    ensure_unlocked(track.id.clone(), track.locked)?;
                    track.clips.retain(|clip| clip.id != clip_id);
                    found = true;
                    break;
                }
            }
            if !found {
                return Err(CommandError::ClipNotFound(clip_id));
            }
        }
        Command::RippleDeleteClip { clip_id } => {
            let track = project
                .tracks
                .iter_mut()
                .find(|track| track.clips.iter().any(|clip| clip.id == clip_id))
                .ok_or_else(|| CommandError::ClipNotFound(clip_id.clone()))?;
            ensure_unlocked(track.id.clone(), track.locked)?;
            let index = track
                .clips
                .iter()
                .position(|clip| clip.id == clip_id)
                .expect("checked above");
            let removed = track.clips.remove(index);
            let shift = removed.duration;
            for clip in &mut track.clips {
                if clip.timeline_start >= removed.end() - 1e-9 {
                    clip.timeline_start -= shift;
                }
            }
        }
        Command::RippleShiftAfter { at, delta } => {
            if !at.is_finite() || at < 0.0 || !delta.is_finite() || at + delta < -1e-9 {
                return Err(CommandError::Invalid(
                    "ripple shift requires a finite time and non-negative resulting position"
                        .into(),
                ));
            }
            for track in &mut project.tracks {
                if track.locked {
                    continue;
                }
                for clip in track
                    .clips
                    .iter_mut()
                    .filter(|clip| clip.timeline_start >= at - 1e-9)
                {
                    clip.timeline_start = (clip.timeline_start + delta).max(0.0);
                }
            }
            for marker in project
                .markers
                .iter_mut()
                .filter(|marker| marker.time >= at - 1e-9)
            {
                marker.time = (marker.time + delta).max(0.0);
            }
        }
        Command::SlipClip {
            clip_id,
            source_delta,
        } => {
            if !source_delta.is_finite() {
                return Err(CommandError::Invalid("slip delta must be finite".into()));
            }
            mutate_clip(project, &clip_id, |clip| {
                clip.source_in = (clip.source_in + source_delta).max(0.0);
            })?;
        }
        Command::RippleInsertTime { at, duration } => {
            if !at.is_finite() || at < 0.0 || !duration.is_finite() || duration <= 0.0 {
                return Err(CommandError::Invalid(
                    "ripple insert requires a positive finite duration".into(),
                ));
            }
            for track in &mut project.tracks {
                if track.locked {
                    continue;
                }
                let spanning: Vec<String> = track
                    .clips
                    .iter()
                    .filter(|clip| at > clip.timeline_start && at < clip.end())
                    .map(|clip| clip.id.clone())
                    .collect();
                for clip_id in spanning {
                    let index = track
                        .clips
                        .iter()
                        .position(|clip| clip.id == clip_id)
                        .expect("collected above");
                    let original = track.clips.remove(index);
                    let left_duration = at - original.timeline_start;
                    let mut left = original.clone();
                    left.id = format!("{}-ripple-left", original.id);
                    left.duration = left_duration;
                    left.transition_out = None;
                    let mut right = original;
                    right.id = format!("{}-ripple-right", right.id);
                    right.timeline_start = at;
                    right.duration -= left_duration;
                    if !right.reverse {
                        right.source_in += left_duration * right.speed;
                    }
                    retime_clip_keyframes(&mut left, 0.0);
                    retime_clip_keyframes(&mut right, left_duration);
                    track.clips.push(left);
                    track.clips.push(right);
                }
                for clip in track
                    .clips
                    .iter_mut()
                    .filter(|clip| clip.timeline_start >= at - 0.000_001)
                {
                    clip.timeline_start += duration;
                }
            }
        }
        Command::OverwriteRange {
            track_id,
            start,
            end,
        } => {
            if !start.is_finite() || !end.is_finite() || start < 0.0 || end <= start {
                return Err(CommandError::Invalid(
                    "overwrite range requires a positive finite interval".into(),
                ));
            }
            let track = project
                .track_mut(&track_id)
                .ok_or_else(|| CommandError::TrackNotFound(track_id.clone()))?;
            ensure_unlocked(track_id.clone(), track.locked)?;
            let original_clips = std::mem::take(&mut track.clips);
            let mut rewritten = Vec::new();
            for clip in original_clips {
                let overlap_start = start.max(clip.timeline_start);
                let overlap_end = end.min(clip.end());
                if overlap_start >= overlap_end - 1e-9 {
                    rewritten.push(clip);
                    continue;
                }
                if overlap_start > clip.timeline_start + 1e-9 {
                    let mut left = clip.clone();
                    left.id = format!("{}-overwrite-left", clip.id);
                    left.duration = overlap_start - clip.timeline_start;
                    left.transition_out = None;
                    retime_clip_keyframes(&mut left, 0.0);
                    rewritten.push(left);
                }
                if overlap_end < clip.end() - 1e-9 {
                    let mut right = clip.clone();
                    right.id = format!("{}-overwrite-right", clip.id);
                    right.timeline_start = overlap_end;
                    right.duration = clip.end() - overlap_end;
                    if !right.reverse {
                        right.source_in += (overlap_end - clip.timeline_start) * right.speed;
                    }
                    retime_clip_keyframes(&mut right, overlap_end - clip.timeline_start);
                    rewritten.push(right);
                }
            }
            rewritten.sort_by(|left, right| {
                left.timeline_start
                    .total_cmp(&right.timeline_start)
                    .then(left.id.cmp(&right.id))
            });
            track.clips = rewritten;
        }
        Command::CloseGap { track_id, at } => {
            let track = project
                .track_mut(&track_id)
                .ok_or_else(|| CommandError::TrackNotFound(track_id.clone()))?;
            ensure_unlocked(track_id.clone(), track.locked)?;
            if track
                .clips
                .iter()
                .any(|clip| at >= clip.timeline_start && at < clip.end())
            {
                return Err(CommandError::Invalid(
                    "cannot close a gap inside a clip".into(),
                ));
            }
            let previous_end = track
                .clips
                .iter()
                .filter(|clip| clip.end() <= at + 0.000_001)
                .map(Clip::end)
                .fold(0.0, f64::max);
            let Some(next_start) = track
                .clips
                .iter()
                .map(|clip| clip.timeline_start)
                .filter(|start| *start >= at - 0.000_001)
                .min_by(|left, right| left.total_cmp(right))
            else {
                return Err(CommandError::Invalid("no clip after gap".into()));
            };
            let gap = next_start - previous_end;
            if gap <= 0.000_001 {
                return Err(CommandError::Invalid("no gap at playhead".into()));
            }
            for clip in track
                .clips
                .iter_mut()
                .filter(|clip| clip.timeline_start >= next_start - 0.000_001)
            {
                clip.timeline_start = (clip.timeline_start - gap).max(0.0);
            }
        }
        Command::RollEdit { clip_id, delta } => {
            if !delta.is_finite() {
                return Err(CommandError::Invalid("roll delta must be finite".into()));
            }
            let mut found = None;
            'tracks: for track in &project.tracks {
                let ordered = track.ordered_clips();
                for index in 0..ordered.len().saturating_sub(1) {
                    if ordered[index].id == clip_id {
                        let left = ordered[index];
                        let right = ordered[index + 1];
                        if (left.end() - right.timeline_start).abs() > 0.000_001 {
                            return Err(CommandError::Invalid(
                                "roll edit requires adjacent clips".into(),
                            ));
                        }
                        found = Some((track.id.clone(), right.id.clone(), left.end()));
                        break 'tracks;
                    }
                }
            }
            let Some((track_id, right_id, boundary)) = found else {
                return Err(CommandError::ClipNotFound(clip_id));
            };
            let new_boundary = boundary + delta;
            let track = project
                .track_mut(&track_id)
                .ok_or_else(|| CommandError::TrackNotFound(track_id.clone()))?;
            ensure_unlocked(track.id.clone(), track.locked)?;
            let left_index = track
                .clips
                .iter()
                .position(|clip| clip.id == clip_id)
                .ok_or_else(|| CommandError::ClipNotFound(clip_id.clone()))?;
            let right_index = track
                .clips
                .iter()
                .position(|clip| clip.id == right_id)
                .ok_or_else(|| CommandError::ClipNotFound(right_id.clone()))?;
            let left_duration = new_boundary - track.clips[left_index].timeline_start;
            let right_duration = track.clips[right_index].end() - new_boundary;
            if left_duration <= 0.000_001 || right_duration <= 0.000_001 {
                return Err(CommandError::Invalid(
                    "roll edit would collapse a clip".into(),
                ));
            }
            track.clips[left_index].duration = left_duration;
            let right = &mut track.clips[right_index];
            right.source_in += delta * right.speed;
            right.timeline_start = new_boundary;
            right.duration = right_duration;
        }
        Command::SlideEdit { clip_id, delta } => {
            if !delta.is_finite() {
                return Err(CommandError::Invalid("slide delta must be finite".into()));
            }
            let mut found = None;
            'tracks: for track in &project.tracks {
                let ordered = track.ordered_clips();
                for index in 1..ordered.len().saturating_sub(1) {
                    if ordered[index].id == clip_id {
                        let previous = ordered[index - 1];
                        let current = ordered[index];
                        let next = ordered[index + 1];
                        if (previous.end() - current.timeline_start).abs() > 0.000_001
                            || (current.end() - next.timeline_start).abs() > 0.000_001
                        {
                            return Err(CommandError::Invalid(
                                "slide edit requires adjacent clips on both sides".into(),
                            ));
                        }
                        found = Some((track.id.clone(), previous.id.clone(), next.id.clone()));
                        break 'tracks;
                    }
                }
            }
            let Some((track_id, previous_id, next_id)) = found else {
                return Err(CommandError::ClipNotFound(clip_id));
            };
            let track = project
                .track_mut(&track_id)
                .ok_or_else(|| CommandError::TrackNotFound(track_id.clone()))?;
            ensure_unlocked(track.id.clone(), track.locked)?;
            let previous_index = track
                .clips
                .iter()
                .position(|clip| clip.id == previous_id)
                .ok_or_else(|| CommandError::ClipNotFound(previous_id.clone()))?;
            let current_index = track
                .clips
                .iter()
                .position(|clip| clip.id == clip_id)
                .ok_or_else(|| CommandError::ClipNotFound(clip_id.clone()))?;
            let next_index = track
                .clips
                .iter()
                .position(|clip| clip.id == next_id)
                .ok_or_else(|| CommandError::ClipNotFound(next_id.clone()))?;
            let previous_duration = track.clips[previous_index].duration + delta;
            let next_duration = track.clips[next_index].duration - delta;
            if previous_duration <= 0.000_001 || next_duration <= 0.000_001 {
                return Err(CommandError::Invalid(
                    "slide edit would collapse a neighboring clip".into(),
                ));
            }
            track.clips[previous_index].duration = previous_duration;
            track.clips[current_index].timeline_start += delta;
            let next = &mut track.clips[next_index];
            next.timeline_start += delta;
            next.source_in += delta * next.speed;
            next.duration = next_duration;
        }
        Command::MoveClip {
            clip_id,
            target_track_id,
            new_start,
        } => {
            if !new_start.is_finite() || new_start < 0.0 {
                return Err(CommandError::Invalid(
                    "move target must be finite and non-negative".into(),
                ));
            }
            if project.track(&target_track_id).is_none() {
                return Err(CommandError::TrackNotFound(target_track_id));
            }
            let (_source_track_id, mut clip) = take_clip(project, &clip_id)?;
            let target = project.track_mut(&target_track_id).expect("checked above");
            ensure_unlocked(target.id.clone(), target.locked)?;
            clip.timeline_start = new_start;
            target.clips.push(clip);
        }
        Command::TrimClip {
            clip_id,
            new_timeline_start,
            new_end,
        } => {
            if !new_timeline_start.is_finite()
                || !new_end.is_finite()
                || new_timeline_start < 0.0
                || new_end <= new_timeline_start
            {
                return Err(CommandError::Invalid(
                    "trim range must be finite and positive".into(),
                ));
            }
            let track = project
                .tracks
                .iter_mut()
                .find(|track| track.clips.iter().any(|clip| clip.id == clip_id))
                .ok_or_else(|| CommandError::ClipNotFound(clip_id.clone()))?;
            ensure_unlocked(track.id.clone(), track.locked)?;
            let clip = track.clip_mut(&clip_id).expect("checked above");
            let old_start = clip.timeline_start;
            if !clip.reverse {
                if new_timeline_start > old_start {
                    clip.source_in += (new_timeline_start - old_start) * clip.speed;
                } else if new_timeline_start < old_start {
                    clip.source_in =
                        (clip.source_in - (old_start - new_timeline_start) * clip.speed).max(0.0);
                }
            }
            clip.timeline_start = new_timeline_start;
            clip.duration = new_end - new_timeline_start;
            let start_shift = new_timeline_start - old_start;
            retime_clip_keyframes(clip, start_shift);
        }
        Command::SplitClip {
            clip_id,
            at,
            left_id,
            right_id,
        } => {
            let ids_invalid = left_id == right_id
                || project.find_clip(&left_id).is_some()
                || project.find_clip(&right_id).is_some();
            let track = project
                .tracks
                .iter_mut()
                .find(|track| track.clips.iter().any(|clip| clip.id == clip_id))
                .ok_or_else(|| CommandError::ClipNotFound(clip_id.clone()))?;
            ensure_unlocked(track.id.clone(), track.locked)?;
            let index = track
                .clips
                .iter()
                .position(|clip| clip.id == clip_id)
                .expect("checked above");
            let original = track.clips.remove(index);
            if at <= original.timeline_start || at >= original.end() {
                track.clips.insert(index, original);
                return Err(CommandError::Invalid(
                    "split point must be inside the clip".into(),
                ));
            }
            if ids_invalid {
                track.clips.insert(index, original);
                return Err(CommandError::Invalid(
                    "split ids must be distinct and unused".into(),
                ));
            }
            let left_duration = at - original.timeline_start;
            let mut left = original.clone();
            left.id = left_id;
            left.duration = left_duration;
            // The outgoing transition belongs to the original clip end, which
            // now lives in the right half; the split point is a hard cut.
            left.transition_out = None;
            left.name = format!("{} A", original.name);
            let mut right = original;
            right.id = right_id;
            right.timeline_start = at;
            right.duration -= left_duration;
            if let Some(transition) = &mut right.transition_out {
                // The inherited end transition must fit the shortened right
                // half; clamp it in the split transaction instead of letting
                // validation reject an otherwise ordinary near-end split.
                transition.duration = transition.duration.min(right.duration);
            }
            if !right.reverse {
                right.source_in += left_duration * right.speed;
            }
            right.name = format!("{} B", right.name);
            retime_clip_keyframes(&mut left, 0.0);
            retime_clip_keyframes(&mut right, left_duration);
            track.clips.push(left);
            track.clips.push(right);
        }
        Command::InsertFreezeFrame {
            clip_id,
            at,
            duration,
            image_path,
            freeze_id,
            left_id,
            right_id,
        } => {
            if duration <= 0.0 || !duration.is_finite() {
                return Err(CommandError::Invalid(
                    "freeze duration must be positive".into(),
                ));
            }
            if project.find_clip(&freeze_id).is_some()
                || project.find_clip(&left_id).is_some()
                || project.find_clip(&right_id).is_some()
                || freeze_id == left_id
                || freeze_id == right_id
                || left_id == right_id
            {
                return Err(CommandError::Invalid(
                    "freeze frame ids must be distinct and unused".into(),
                ));
            }
            let track = project
                .tracks
                .iter_mut()
                .find(|track| track.clips.iter().any(|clip| clip.id == clip_id))
                .ok_or_else(|| CommandError::ClipNotFound(clip_id.clone()))?;
            ensure_unlocked(track.id.clone(), track.locked)?;
            let index = track
                .clips
                .iter()
                .position(|clip| clip.id == clip_id)
                .expect("checked above");
            let original = track.clips.remove(index);
            if at <= original.timeline_start || at >= original.end() {
                track.clips.insert(index, original);
                return Err(CommandError::Invalid(
                    "freeze point must be inside the clip".into(),
                ));
            }
            let left_duration = at - original.timeline_start;
            let mut left = original.clone();
            left.id = left_id;
            left.duration = left_duration;
            left.transition_out = None;
            left.name = format!("{} A", original.name);
            let mut right = original.clone();
            right.id = right_id;
            right.timeline_start = at;
            right.duration -= left_duration;
            if !right.reverse {
                right.source_in += left_duration * right.speed;
            }
            right.name = format!("{} B", original.name);
            retime_clip_keyframes(&mut left, 0.0);
            retime_clip_keyframes(&mut right, left_duration);
            track.clips.push(left);
            track.clips.push(right);
            for clip in track
                .clips
                .iter_mut()
                .filter(|clip| clip.timeline_start >= at - 0.000_001)
            {
                clip.timeline_start += duration;
            }
            track.clips.push(Clip {
                id: freeze_id,
                name: format!("{} freeze", original.name),
                enabled: original.enabled,
                color: original.color.clone(),
                asset: crate::model::AssetRef {
                    path: image_path,
                    proxy_path: None,
                    media_type: crate::model::AssetType::Image,
                },
                text_content: None,
                text_style: None,
                timeline_start: at,
                duration,
                source_in: 0.0,
                speed: 1.0,
                maintain_pitch: true,
                reverse: false,
                loop_source: false,
                freeze_frame: None,
                optical_flow: false,
                fit_mode: crate::model::FitMode::Fit,
                crop: crate::model::Crop::default(),
                mask: None,
                transition_out: None,
                blend_mode: crate::model::BlendMode::Normal,
                transform: crate::model::Transform::default(),
                opacity: 1.0,
                volume: 0.0,
                pan: 0.0,
                effects: Vec::new(),
                keyframes: Vec::new(),
                group_id: None,
            });
        }
        Command::SetOpacity { clip_id, opacity } => {
            if !opacity.is_finite() || !(0.0..=1.0).contains(&opacity) {
                return Err(CommandError::Invalid(
                    "opacity must be between 0 and 1".into(),
                ));
            }
            mutate_clip(project, &clip_id, |clip| clip.opacity = opacity)?;
        }
        Command::SetPan { clip_id, pan } => {
            mutate_clip(project, &clip_id, |clip| clip.pan = pan)?;
        }
        Command::RenameClip { clip_id, name } => {
            mutate_clip(project, &clip_id, |clip| clip.name = name)?;
        }
        Command::SetClipColor { clip_id, color } => {
            mutate_clip(project, &clip_id, |clip| clip.color = color)?;
        }
        Command::SetSpeed { clip_id, speed } => {
            mutate_clip(project, &clip_id, |clip| clip.speed = speed)?;
        }
        Command::SetSpeedPreserveSource { clip_id, speed } => {
            mutate_clip(project, &clip_id, |clip| {
                let source_duration = clip.source_duration();
                clip.speed = speed;
                clip.duration = (source_duration / speed.max(0.000_001)).max(0.001);
            })?;
        }
        Command::SetReverse { clip_id, reverse } => {
            mutate_clip(project, &clip_id, |clip| clip.reverse = reverse)?;
        }
        Command::SetMaintainPitch {
            clip_id,
            maintain_pitch,
        } => {
            mutate_clip(project, &clip_id, |clip| {
                clip.maintain_pitch = maintain_pitch;
            })?;
        }
        Command::SetLoopSource {
            clip_id,
            loop_source,
        } => {
            mutate_clip(project, &clip_id, |clip| clip.loop_source = loop_source)?;
        }
        Command::SetFreezeFrame {
            clip_id,
            freeze_frame,
        } => {
            mutate_clip(project, &clip_id, |clip| clip.freeze_frame = freeze_frame)?;
        }
        Command::ApplyClipAnimation { clip_id, preset } => {
            mutate_clip(project, &clip_id, |clip| apply_clip_animation(clip, preset))?;
        }
        Command::ApplyAudioFades {
            clip_id,
            fade_in,
            fade_out,
        } => {
            mutate_clip(project, &clip_id, |clip| {
                clip.keyframes.retain(|track| track.property != "volume");
                let fade_in = fade_in.clamp(0.0, clip.duration);
                let fade_out = fade_out.clamp(0.0, clip.duration - fade_in);
                if fade_in <= 0.000_001 && fade_out <= 0.000_001 {
                    return;
                }
                let volume = clip.volume;
                let end = clip.duration;
                let mut points = Vec::new();
                if fade_in > 0.000_001 {
                    points.push((0.0, 0.0));
                    points.push((fade_in, volume));
                }
                if fade_out > 0.000_001 {
                    points.push(((end - fade_out).max(fade_in), volume));
                    points.push((end, 0.0));
                }
                points.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
                points.dedup_by(|a, b| (a.0 - b.0).abs() < 0.000_001);
                clip.keyframes.push(crate::model::KeyframeTrack {
                    property: "volume".into(),
                    points: points
                        .into_iter()
                        .map(|(time, value)| crate::model::Keyframe {
                            time,
                            value,
                            easing: crate::model::Easing::Linear,
                            bezier: None,
                        })
                        .collect(),
                });
            })?;
        }
        Command::SetOpticalFlow {
            clip_id,
            optical_flow,
        } => {
            mutate_clip(project, &clip_id, |clip| clip.optical_flow = optical_flow)?;
        }
        Command::SetFitMode { clip_id, fit_mode } => {
            mutate_clip(project, &clip_id, |clip| clip.fit_mode = fit_mode)?;
        }
        Command::SetClipEnabled { clip_id, enabled } => {
            mutate_clip(project, &clip_id, |clip| clip.enabled = enabled)?;
        }
        Command::SetVolume { clip_id, volume } => {
            if !volume.is_finite() || !(0.0..=10.0).contains(&volume) {
                return Err(CommandError::Invalid(
                    "volume must be between 0 and 10".into(),
                ));
            }
            mutate_clip(project, &clip_id, |clip| clip.volume = volume)?;
        }
        Command::SetTextContent { clip_id, text } => {
            mutate_clip(project, &clip_id, |clip| {
                clip.text_content = Some(text.clone())
            })?;
        }
        Command::SetTextStyle { clip_id, style } => {
            mutate_clip(project, &clip_id, |clip| {
                clip.text_style = Some(style.clone())
            })?;
        }
        Command::SetEffects { clip_id, effects } => {
            mutate_clip(project, &clip_id, |clip| clip.effects = effects.clone())?;
        }
        Command::SetMask { clip_id, mask } => {
            mutate_clip(project, &clip_id, |clip| clip.mask = mask)?;
        }
        Command::SetCrop { clip_id, crop } => {
            mutate_clip(project, &clip_id, |clip| clip.crop = crop.clone())?;
        }
        Command::SetTransitionOut {
            clip_id,
            transition,
        } => {
            mutate_clip(project, &clip_id, |clip| {
                clip.transition_out = transition.clone()
            })?;
        }
        Command::SetKeyframes { clip_id, keyframes } => {
            mutate_clip(project, &clip_id, |clip| clip.keyframes = keyframes.clone())?;
        }
        Command::SetBlendMode {
            clip_id,
            blend_mode,
        } => {
            mutate_clip(project, &clip_id, |clip| clip.blend_mode = blend_mode)?;
        }
        Command::SetTransform { clip_id, transform } => {
            if !transform.x.is_finite()
                || !transform.y.is_finite()
                || !transform.scale_x.is_finite()
                || !transform.scale_y.is_finite()
                || !transform.rotation_degrees.is_finite()
            {
                return Err(CommandError::Invalid("transform must be finite".into()));
            }
            mutate_clip(project, &clip_id, |clip| clip.transform = transform.clone())?;
        }
    }
    Ok(())
}

/// Shifts every keyframe time in a clip by a constant offset — used when
/// clip content slips inside its timeline span, keeping the animation
/// anchored to the same source moments instead of the same timeline
/// positions. Curves are affine in time, so a pure shift is exact.
pub fn retime_clip_keyframes(clip: &mut crate::model::Clip, time_offset: f64) {
    for track in &mut clip.keyframes {
        for point in &mut track.points {
            point.time -= time_offset;
        }
        track
            .points
            .retain(|point| point.time >= -0.000_001 && point.time <= clip.duration + 0.000_001);
        for point in &mut track.points {
            point.time = point.time.max(0.0).min(clip.duration);
        }
    }
    clip.keyframes.retain(|track| !track.points.is_empty());
}

pub fn unique_clip_id(project: &Project, base: &str) -> String {
    let mut candidate = base.to_string();
    let mut counter = 2;
    while project
        .tracks
        .iter()
        .flat_map(|track| &track.clips)
        .any(|clip| clip.id == candidate)
    {
        candidate = format!("{base}-{counter}");
        counter += 1;
    }
    candidate
}

pub fn unique_transition_id(project: &Project, base: &str) -> String {
    let mut candidate = format!("{base}-copy");
    let mut counter = 2;
    while project
        .tracks
        .iter()
        .flat_map(|track| &track.clips)
        .filter_map(|clip| clip.transition_out.as_ref())
        .any(|transition| transition.id == candidate)
    {
        candidate = format!("{base}-copy-{counter}");
        counter += 1;
    }
    candidate
}

fn first_free_start(track: &Track, desired: f64, duration: f64) -> f64 {
    let mut start = desired.max(0.0);
    loop {
        let end = start + duration;
        if let Some(conflict) = track
            .clips
            .iter()
            .find(|clip| start < clip.end() && clip.timeline_start < end)
        {
            start = conflict.end();
        } else {
            return start;
        }
    }
}

fn take_clip(project: &mut Project, clip_id: &str) -> Result<(String, Clip), CommandError> {
    for track in &mut project.tracks {
        if let Some(index) = track.clips.iter().position(|clip| clip.id == clip_id) {
            ensure_unlocked(track.id.clone(), track.locked)?;
            return Ok((track.id.clone(), track.clips.remove(index)));
        }
    }
    Err(CommandError::ClipNotFound(clip_id.into()))
}

fn upsert_animation_keyframe(
    clip: &mut Clip,
    property: &str,
    time: f64,
    value: f64,
    easing: crate::model::Easing,
) {
    let track = clip
        .keyframes
        .iter_mut()
        .find(|track| track.property == property);
    if let Some(track) = track {
        if track.points.iter().any(|point| (point.time - time).abs() < 0.000_001) {
            return;
        }
        track.points.push(crate::model::Keyframe {
            time,
            value,
            easing,
            bezier: None,
        });
        track.points.sort_by(|a, b| a.time.total_cmp(&b.time));
    } else {
        clip.keyframes.push(crate::model::KeyframeTrack {
            property: property.to_string(),
            points: vec![crate::model::Keyframe {
                time,
                value,
                easing,
                bezier: None,
            }],
        });
    }
}

/// Entrance/exit animations are synthesized as ordinary keyframes so they
/// stay editable in the curve editor and need no render pipeline support.
fn apply_clip_animation(clip: &mut Clip, preset: ClipAnimationPreset) {
    let span = (clip.duration * 0.25).clamp(0.2, 1.0);
    let end = clip.duration;
    let ease_in = crate::model::Easing::EaseOut;
    let ease_out = crate::model::Easing::EaseIn;
    match preset {
        ClipAnimationPreset::FadeIn => {
            upsert_animation_keyframe(clip, "opacity", 0.0, 0.0, crate::model::Easing::Linear);
            upsert_animation_keyframe(clip, "opacity", span, 1.0, ease_in);
        }
        ClipAnimationPreset::FadeOut => {
            upsert_animation_keyframe(clip, "opacity", end - span, 1.0, crate::model::Easing::Linear);
            upsert_animation_keyframe(clip, "opacity", end, 0.0, ease_out);
        }
        ClipAnimationPreset::ZoomIn => {
            for property in ["transform.scale_x", "transform.scale_y"] {
                upsert_animation_keyframe(clip, property, 0.0, 0.3, crate::model::Easing::Linear);
                upsert_animation_keyframe(clip, property, span, 1.0, ease_in);
            }
            upsert_animation_keyframe(clip, "opacity", 0.0, 0.0, crate::model::Easing::Linear);
            upsert_animation_keyframe(clip, "opacity", span * 0.6, 1.0, ease_in);
        }
        ClipAnimationPreset::ZoomOut => {
            for property in ["transform.scale_x", "transform.scale_y"] {
                upsert_animation_keyframe(clip, property, end - span, 1.0, crate::model::Easing::Linear);
                upsert_animation_keyframe(clip, property, end, 0.3, ease_out);
            }
            upsert_animation_keyframe(clip, "opacity", end - span * 0.6, 1.0, crate::model::Easing::Linear);
            upsert_animation_keyframe(clip, "opacity", end, 0.0, ease_out);
        }
        ClipAnimationPreset::SlideInLeft => {
            upsert_animation_keyframe(clip, "transform.x", 0.0, clip.transform.x - 400.0, crate::model::Easing::Linear);
            upsert_animation_keyframe(clip, "transform.x", span, clip.transform.x, ease_in);
        }
        ClipAnimationPreset::SlideInRight => {
            upsert_animation_keyframe(clip, "transform.x", 0.0, clip.transform.x + 400.0, crate::model::Easing::Linear);
            upsert_animation_keyframe(clip, "transform.x", span, clip.transform.x, ease_in);
        }
        ClipAnimationPreset::SlideOutLeft => {
            upsert_animation_keyframe(clip, "transform.x", end - span, clip.transform.x, crate::model::Easing::Linear);
            upsert_animation_keyframe(clip, "transform.x", end, clip.transform.x - 400.0, ease_out);
        }
        ClipAnimationPreset::SlideOutRight => {
            upsert_animation_keyframe(clip, "transform.x", end - span, clip.transform.x, crate::model::Easing::Linear);
            upsert_animation_keyframe(clip, "transform.x", end, clip.transform.x + 400.0, ease_out);
        }
        ClipAnimationPreset::RotateIn => {
            upsert_animation_keyframe(clip, "transform.rotation_degrees", 0.0, clip.transform.rotation_degrees - 180.0, crate::model::Easing::Linear);
            upsert_animation_keyframe(clip, "transform.rotation_degrees", span, clip.transform.rotation_degrees, ease_in);
            upsert_animation_keyframe(clip, "opacity", 0.0, 0.0, crate::model::Easing::Linear);
            upsert_animation_keyframe(clip, "opacity", span * 0.6, 1.0, ease_in);
        }
        ClipAnimationPreset::RotateOut => {
            upsert_animation_keyframe(clip, "transform.rotation_degrees", end - span, clip.transform.rotation_degrees, crate::model::Easing::Linear);
            upsert_animation_keyframe(clip, "transform.rotation_degrees", end, clip.transform.rotation_degrees + 180.0, ease_out);
            upsert_animation_keyframe(clip, "opacity", end - span * 0.6, 1.0, crate::model::Easing::Linear);
            upsert_animation_keyframe(clip, "opacity", end, 0.0, ease_out);
        }
        ClipAnimationPreset::Spin => {
            for turn in 0..=4 {
                let time = end * f64::from(turn) / 4.0;
                upsert_animation_keyframe(clip, "transform.rotation_degrees", time, clip.transform.rotation_degrees + time / end * 360.0, crate::model::Easing::Linear);
            }
        }
        ClipAnimationPreset::BounceIn => {
            for property in ["transform.scale_x", "transform.scale_y"] {
                upsert_animation_keyframe(clip, property, 0.0, 0.0, crate::model::Easing::Linear);
                upsert_animation_keyframe(clip, property, span * 0.6, 1.1, crate::model::Easing::Linear);
                upsert_animation_keyframe(clip, property, span * 0.8, 0.95, crate::model::Easing::Linear);
                upsert_animation_keyframe(clip, property, span, 1.0, ease_in);
            }
        }
        ClipAnimationPreset::Typewriter => {
            // characters appear left-to-right — an anchored rectangle mask
            // widening over the clip. mask width keyframes clip in place,
            // unlike crop which recenters overlay layers
            if clip.mask.is_none() {
                clip.mask = Some(crate::model::Mask {
                    kind: crate::model::MaskKind::Rectangle,
                    x: 0.0,
                    y: 0.0,
                    width: 1.0,
                    height: 1.0,
                    feather: 0.0,
                    rotation_degrees: 0.0,
                    points: Vec::new(),
                    invert: false,
                });
            }
            upsert_animation_keyframe(clip, "mask.width", 0.0, 0.001, crate::model::Easing::Linear);
            upsert_animation_keyframe(
                clip,
                "mask.width",
                (end * 0.6).max(span),
                1.0,
                crate::model::Easing::Linear,
            );
        }
        ClipAnimationPreset::FadeUp => {
            upsert_animation_keyframe(clip, "transform.y", 0.0, clip.transform.y + 40.0, crate::model::Easing::Linear);
            upsert_animation_keyframe(clip, "transform.y", span, clip.transform.y, ease_in);
            upsert_animation_keyframe(clip, "opacity", 0.0, 0.0, crate::model::Easing::Linear);
            upsert_animation_keyframe(clip, "opacity", span, 1.0, ease_in);
        }
        ClipAnimationPreset::KenBurns => {
            // iMovie's signature stills move: slow zoom with a gentle drift
            // across the full clip length
            for property in ["transform.scale_x", "transform.scale_y"] {
                upsert_animation_keyframe(clip, property, 0.0, 1.0, crate::model::Easing::Linear);
                upsert_animation_keyframe(clip, property, end, 1.15, crate::model::Easing::Linear);
            }
            upsert_animation_keyframe(clip, "transform.x", 0.0, clip.transform.x - 24.0, crate::model::Easing::Linear);
            upsert_animation_keyframe(clip, "transform.x", end, clip.transform.x + 24.0, crate::model::Easing::Linear);
            upsert_animation_keyframe(clip, "transform.y", 0.0, clip.transform.y - 14.0, crate::model::Easing::Linear);
            upsert_animation_keyframe(clip, "transform.y", end, clip.transform.y + 14.0, crate::model::Easing::Linear);
        }
        ClipAnimationPreset::Shake => {
            let shakes = 8;
            for index in 0..=shakes {
                let time = end * f64::from(index) / f64::from(shakes);
                let direction = if index % 2 == 0 { 1.0 } else { -1.0 };
                upsert_animation_keyframe(clip, "transform.x", time, clip.transform.x + direction * 12.0, crate::model::Easing::Linear);
            }
        }
    }
}

fn mutate_clip(
    project: &mut Project,
    clip_id: &str,
    mutate: impl FnOnce(&mut Clip),
) -> Result<(), CommandError> {
    for track in &mut project.tracks {
        if let Some(clip) = track.clips.iter_mut().find(|clip| clip.id == clip_id) {
            ensure_unlocked(track.id.clone(), track.locked)?;
            mutate(clip);
            return Ok(());
        }
    }
    Err(CommandError::ClipNotFound(clip_id.into()))
}

fn ensure_unlocked(track_id: String, locked: bool) -> Result<(), CommandError> {
    if locked {
        Err(CommandError::TrackLocked(track_id))
    } else {
        Ok(())
    }
}
