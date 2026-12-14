//! Render graph intermediate representation.
//!
//! The project timeline lowered into a node graph of source, transform,
//! blend and transition operations. Export and preview both consume
//! this IR instead of walking the timeline directly: the graph is where
//! handle math, z-order and effect ordering are resolved once, so the
//! FFmpeg filter generator and the compositors share one semantics.

use crate::model::{Project, TrackKind};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeId(pub u64);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NodeKind {
    Source,
    TimeMap,
    Decode,
    Transform,
    Effect,
    Transition,
    Mask,
    Blend,
    TrackComposite,
    AudioMix,
    Output,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderNode {
    pub id: NodeId,
    pub kind: NodeKind,
    pub dependencies: Vec<NodeId>,
    pub content_version: u64,
}

#[derive(Debug, Default, Clone)]
pub struct RenderGraph {
    nodes: BTreeMap<NodeId, RenderNode>,
    cache: HashMap<NodeId, u64>,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum GraphError {
    #[error("duplicate node id {0:?}")]
    DuplicateNode(NodeId),
    #[error("missing dependency {0:?}")]
    MissingDependency(NodeId),
    #[error("dependency cycle through {0:?}")]
    Cycle(NodeId),
    #[error("node not found {0:?}")]
    MissingNode(NodeId),
}

impl RenderGraph {
    pub fn add_node(&mut self, node: RenderNode) -> Result<(), GraphError> {
        if self.nodes.contains_key(&node.id) {
            return Err(GraphError::DuplicateNode(node.id));
        }
        for dependency in &node.dependencies {
            if *dependency == node.id || !self.nodes.contains_key(dependency) {
                return Err(GraphError::MissingDependency(*dependency));
            }
        }
        self.nodes.insert(node.id, node.clone());
        self.evaluation_order().map_err(|_| {
            self.nodes.remove(&node.id);
            GraphError::Cycle(node.id)
        })?;
        Ok(())
    }

    pub fn node(&self, id: NodeId) -> Option<&RenderNode> {
        self.nodes.get(&id)
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Topologically sorts the graph so every node evaluates after its
    /// inputs, rejecting cycles. Layered compositing is inherently
    /// acyclic, so a cycle means corrupted project data — better a hard
    /// error at render time than silently dropping layers.
    pub fn evaluation_order(&self) -> Result<Vec<NodeId>, GraphError> {
        #[derive(Clone, Copy, PartialEq)]
        enum State {
            Visiting,
            Done,
        }
        fn visit(
            id: NodeId,
            graph: &RenderGraph,
            states: &mut HashMap<NodeId, State>,
            output: &mut Vec<NodeId>,
        ) -> Result<(), GraphError> {
            match states.get(&id) {
                Some(State::Done) => return Ok(()),
                Some(State::Visiting) => return Err(GraphError::Cycle(id)),
                None => {}
            }
            states.insert(id, State::Visiting);
            let node = graph.nodes.get(&id).ok_or(GraphError::MissingNode(id))?;
            for dependency in &node.dependencies {
                visit(*dependency, graph, states, output)?;
            }
            states.insert(id, State::Done);
            output.push(id);
            Ok(())
        }

        let mut states = HashMap::new();
        let mut output = Vec::new();
        for id in self.nodes.keys().copied() {
            visit(id, self, &mut states, &mut output)?;
        }
        Ok(output)
    }

    /// Marks a node content version as changed and returns all nodes whose cache
    /// must be invalidated: the node itself plus every transitive dependent.
    /// Marks `root` and everything downstream of it dirty. Frame caches
    /// key on clean-ness, so an edit deep in the graph (say one overlay's
    /// opacity) only forces re-evaluation of the nodes it actually feeds
    /// — the rest of the composite survives in cache.
    pub fn invalidate_from(&mut self, root: NodeId) -> Result<Vec<NodeId>, GraphError> {
        if !self.nodes.contains_key(&root) {
            return Err(GraphError::MissingNode(root));
        }
        let mut dependents: HashMap<NodeId, Vec<NodeId>> = HashMap::new();
        for node in self.nodes.values() {
            for dependency in &node.dependencies {
                dependents.entry(*dependency).or_default().push(node.id);
            }
        }
        let mut invalidated = BTreeSet::new();
        let mut stack = vec![root];
        while let Some(id) = stack.pop() {
            if !invalidated.insert(id) {
                continue;
            }
            self.cache.remove(&id);
            if let Some(children) = dependents.get(&id) {
                stack.extend(children.iter().copied());
            }
        }
        Ok(invalidated.into_iter().collect())
    }

    pub fn cache_insert_clean(&mut self, id: NodeId) -> Result<(), GraphError> {
        let node = self.nodes.get(&id).ok_or(GraphError::MissingNode(id))?;
        self.cache.insert(id, node.content_version);
        Ok(())
    }

    pub fn cache_is_clean(&self, id: NodeId) -> bool {
        self.nodes
            .get(&id)
            .is_some_and(|node| self.cache.get(&id) == Some(&node.content_version))
    }
}

/// Builds a deterministic logical render graph for a project. The FFmpeg backend
/// does not execute this graph yet; it is the clean-room semantic model used for
/// cache invalidation and for the future incremental compositor.
pub fn build_project_graph(project: &Project) -> Result<RenderGraph, GraphError> {
    fn stable_id(parts: &[&str]) -> NodeId {
        use std::collections::hash_map::DefaultHasher;
        use std::hash::{Hash, Hasher};
        let mut hasher = DefaultHasher::new();
        parts.hash(&mut hasher);
        NodeId(hasher.finish())
    }
    fn node(id: NodeId, kind: NodeKind, dependencies: Vec<NodeId>) -> RenderNode {
        RenderNode {
            id,
            kind,
            dependencies,
            content_version: 1,
        }
    }

    let mut graph = RenderGraph::default();
    let mut clip_effects = HashMap::new();
    let mut track_visual_outputs: HashMap<String, Vec<NodeId>> = HashMap::new();
    let mut audio_outputs = Vec::new();

    for track in &project.tracks {
        for clip in &track.clips {
            let source = stable_id(&["source", &clip.id]);
            let time_map = stable_id(&["time-map", &clip.id]);
            let transform = stable_id(&["transform", &clip.id]);
            let effect = stable_id(&["effect", &clip.id]);
            graph.add_node(node(source, NodeKind::Source, Vec::new()))?;
            graph.add_node(node(time_map, NodeKind::TimeMap, vec![source]))?;
            graph.add_node(node(transform, NodeKind::Transform, vec![time_map]))?;
            graph.add_node(node(effect, NodeKind::Effect, vec![transform]))?;
            clip_effects.insert(clip.id.clone(), effect);
            if track.kind == TrackKind::Audio {
                audio_outputs.push(effect);
            } else {
                track_visual_outputs
                    .entry(track.id.clone())
                    .or_default()
                    .push(effect);
            }
        }
    }

    for track in &project.tracks {
        let ordered = track.ordered_clips();
        for (index, clip) in ordered.iter().enumerate() {
            let Some(transition) = &clip.transition_out else {
                continue;
            };
            let Some(next) = ordered.get(index + 1) else {
                continue;
            };
            let Some(left) = clip_effects.get(&clip.id).copied() else {
                continue;
            };
            let Some(right) = clip_effects.get(&next.id).copied() else {
                continue;
            };
            let transition_node = stable_id(&["transition", &transition.id]);
            graph.add_node(node(
                transition_node,
                NodeKind::Transition,
                vec![left, right],
            ))?;
            if let Some(outputs) = track_visual_outputs.get_mut(&track.id) {
                outputs.retain(|output| *output != left && *output != right);
                outputs.push(transition_node);
            }
        }
    }

    let mut output_dependencies = Vec::new();
    for (track_id, outputs) in track_visual_outputs {
        if outputs.is_empty() {
            continue;
        }
        let composite = stable_id(&["track-composite", &track_id]);
        graph.add_node(node(composite, NodeKind::TrackComposite, outputs))?;
        output_dependencies.push(composite);
    }
    if !audio_outputs.is_empty() {
        let audio_mix = stable_id(&["audio-mix", &project.id]);
        graph.add_node(node(audio_mix, NodeKind::AudioMix, audio_outputs))?;
        output_dependencies.push(audio_mix);
    }
    let output = stable_id(&["output", &project.id]);
    graph.add_node(node(output, NodeKind::Output, output_dependencies))?;
    Ok(graph)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(id: u64, deps: &[u64]) -> RenderNode {
        RenderNode {
            id: NodeId(id),
            kind: NodeKind::Effect,
            dependencies: deps.iter().copied().map(NodeId).collect(),
            content_version: 1,
        }
    }

    #[test]
    fn topological_order_places_dependencies_first() {
        let mut graph = RenderGraph::default();
        graph.add_node(node(1, &[])).unwrap();
        graph.add_node(node(2, &[1])).unwrap();
        graph.add_node(node(3, &[2])).unwrap();
        assert_eq!(
            graph.evaluation_order().unwrap(),
            vec![NodeId(1), NodeId(2), NodeId(3)]
        );
    }

    #[test]
    fn invalidates_transitive_dependents() {
        let mut graph = RenderGraph::default();
        graph.add_node(node(1, &[])).unwrap();
        graph.add_node(node(2, &[1])).unwrap();
        graph.add_node(node(3, &[2])).unwrap();
        graph.add_node(node(4, &[1])).unwrap();
        assert_eq!(
            graph.invalidate_from(NodeId(1)).unwrap(),
            vec![NodeId(1), NodeId(2), NodeId(3), NodeId(4)]
        );
    }

    #[test]
    fn cache_cleanliness_tracks_versions() {
        let mut graph = RenderGraph::default();
        graph.add_node(node(1, &[])).unwrap();
        graph.cache_insert_clean(NodeId(1)).unwrap();
        assert!(graph.cache_is_clean(NodeId(1)));
        graph.invalidate_from(NodeId(1)).unwrap();
        assert!(!graph.cache_is_clean(NodeId(1)));
    }
}
