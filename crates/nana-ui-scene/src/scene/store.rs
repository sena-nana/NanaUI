//! The retained primitives: each at a fixed place, what every frame reads of
//! them in columns.
//!
//! A primitive is named by its node and slot ([`PrimitiveId`]), which says
//! nothing of where it is held. The store gives it a small number when it is
//! first written ([`PrimitiveHandle`]) and keeps it there until it is
//! removed: written again, or put under another ancestor, it is at the same
//! place. A reader that keeps something per primitive can therefore keep it
//! in an array rather than in a map of ids.
//!
//! What a frame asks of every primitive (whether it is what it was, whose it
//! is, whether it cuts itself) is in columns of its own beside the rows, so
//! a pass that finds nothing to do never brings a row into the cache. The
//! columns are derived from the row where it is written and nowhere else:
//! a row is only lent out for writing inside [`PrimitiveStore::update`],
//! [`PrimitiveStore::update_node`] and [`PrimitiveStore::update_all`], which
//! put them right on the way out.

use super::*;

/// Where the scene holds a primitive: a small number, fixed while the scene
/// holds it, and given to another primitive once it does not.
///
/// It names a place, not a primitive: a reader that keeps one across frames
/// tells whether the place still holds what it did by the [`DrawStamp`]
/// there, which no two writes share.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PrimitiveHandle(u32);

impl PrimitiveHandle {
    /// The place as an index: below [`UiScene::primitive_places`].
    pub const fn index(self) -> usize {
        self.0 as usize
    }
}

/// What a pass over every primitive asks before it reads one.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub(super) struct RowTraits(u8);

impl RowTraits {
    /// It has clips of its own beside the ones it inherited.
    pub(super) const OWN_CLIPS: Self = Self(1);
    /// [`ScenePrimitive::outside_own_layer`].
    pub(super) const OUTSIDE_OWN_LAYER: Self = Self(1 << 1);
    /// Its colours are outside the standard range.
    pub(super) const EXTENDED_COLOR: Self = Self(1 << 2);

    fn of(held: &RetainedPrimitive) -> Self {
        let mut bits = 0;
        for (bit, set) in [
            (
                Self::OWN_CLIPS,
                held.inherited_clips < held.primitive.clips.len(),
            ),
            (Self::OUTSIDE_OWN_LAYER, held.primitive.outside_own_layer),
            (
                Self::EXTENDED_COLOR,
                held.primitive.kind.has_extended_color(),
            ),
        ] {
            if set {
                bits |= bit.0;
            }
        }
        Self(bits)
    }

    pub(super) const fn has(self, bit: Self) -> bool {
        self.0 & bit.0 != 0
    }
}

/// See the [module docs](self).
#[derive(Debug, Clone, Default)]
pub(super) struct PrimitiveStore {
    /// Every primitive held, by node and slot: what a query by node ranges
    /// over.
    index: BTreeMap<PrimitiveId, PrimitiveHandle>,
    /// The column of nodes; of a free place, whatever was there last.
    nodes: Vec<StableNodeId>,
    /// The column of writes: a number no other write of any primitive in the
    /// process has. Zero for a free place.
    written: Vec<u64>,
    /// Empty for a free place.
    traits: Vec<RowTraits>,
    rows: Vec<Option<RetainedPrimitive>>,
    free: Vec<PrimitiveHandle>,
    /// The places written, as they are.
    pub(super) changed: super::draw_log::DrawLog<PrimitiveHandle>,
}

impl PrimitiveStore {
    /// Fewer places than this are never worth giving back.
    const SPARSE_FROM: usize = 1024;

    pub(super) fn len(&self) -> usize {
        self.index.len()
    }

    /// How many places there are, taken or free.
    pub(super) fn places(&self) -> usize {
        self.rows.len()
    }

    pub(super) fn handle_of(&self, id: &PrimitiveId) -> Option<PrimitiveHandle> {
        self.index.get(id).copied()
    }

    #[cfg(debug_assertions)]
    pub(super) fn contains_key(&self, id: &PrimitiveId) -> bool {
        self.index.contains_key(id)
    }

    pub(super) fn get(&self, id: &PrimitiveId) -> Option<&RetainedPrimitive> {
        self.at(*self.index.get(id)?)
    }

    pub(super) fn at(&self, handle: PrimitiveHandle) -> Option<&RetainedPrimitive> {
        self.rows.get(handle.index())?.as_ref()
    }

    pub(super) fn node_at(&self, handle: PrimitiveHandle) -> StableNodeId {
        self.nodes[handle.index()]
    }

    pub(super) fn written_at(&self, handle: PrimitiveHandle) -> u64 {
        self.written[handle.index()]
    }

    pub(super) fn traits_at(&self, handle: PrimitiveHandle) -> RowTraits {
        self.traits[handle.index()]
    }

    fn settle(&mut self, handle: PrimitiveHandle) {
        let at = handle.index();
        if let Some(held) = &self.rows[at] {
            self.nodes[at] = held.primitive.node;
            self.written[at] = next_primitive_revision();
            self.changed.push(handle);
            self.traits[at] = RowTraits::of(held);
        } else {
            self.written[at] = 0;
            self.traits[at] = RowTraits::default();
        }
    }

    /// Holds `held`, which is not held yet.
    pub(super) fn insert(&mut self, held: RetainedPrimitive) -> PrimitiveHandle {
        let id = held.primitive.id;
        let handle = self.free.pop().unwrap_or_else(|| {
            let at = u32::try_from(self.rows.len()).expect("fewer than 2^32 primitives");
            self.nodes.push(held.primitive.node);
            self.written.push(0);
            self.traits.push(RowTraits::default());
            self.rows.push(None);
            PrimitiveHandle(at)
        });
        let before = self.index.insert(id, handle);
        debug_assert!(before.is_none(), "{id:?} is held already");
        self.rows[handle.index()] = Some(held);
        self.settle(handle);
        handle
    }

    pub(super) fn remove(&mut self, id: &PrimitiveId) -> Option<RetainedPrimitive> {
        let handle = self.index.remove(id)?;
        let held = self.rows[handle.index()].take();
        self.settle(handle);
        self.free.push(handle);
        held
    }

    /// Takes a row out to be written and leaves it its place, which
    /// [`Self::put_back`] fills: in between nothing is held there.
    pub(super) fn lift(
        &mut self,
        id: &PrimitiveId,
    ) -> Option<(PrimitiveHandle, RetainedPrimitive)> {
        let handle = *self.index.get(id)?;
        Some((handle, self.rows[handle.index()].take()?))
    }

    pub(super) fn put_back(&mut self, handle: PrimitiveHandle, held: RetainedPrimitive) {
        debug_assert_eq!(self.index.get(&held.primitive.id), Some(&handle));
        debug_assert!(self.rows[handle.index()].is_none());
        self.rows[handle.index()] = Some(held);
        self.settle(handle);
    }

    /// Lends a row out to be written. It counts as written whatever `write`
    /// did: a caller that finds it has nothing to write asks first.
    pub(super) fn update<R>(
        &mut self,
        handle: PrimitiveHandle,
        write: impl FnOnce(&mut RetainedPrimitive) -> R,
    ) -> Option<R> {
        let answer = write(self.rows.get_mut(handle.index())?.as_mut()?);
        self.settle(handle);
        Some(answer)
    }

    /// Lends each row of `node` out to be written, in slot order.
    pub(super) fn update_node(
        &mut self,
        node: StableNodeId,
        mut write: impl FnMut(&mut RetainedPrimitive),
    ) {
        let handles: Vec<PrimitiveHandle> = self
            .index
            .range(node_range(node))
            .map(|(_, &handle)| handle)
            .collect();
        for handle in handles {
            let _ = self.update(handle, &mut write);
        }
    }

    /// Lends every row out to have its place in the paint order written:
    /// what no draw reads of a primitive, so none of them counts as written.
    pub(super) fn update_order(
        &mut self,
        mut write: impl FnMut(PrimitiveHandle, &mut RetainedPrimitive),
    ) {
        for (at, row) in self.rows.iter_mut().enumerate() {
            if let Some(held) = row {
                write(PrimitiveHandle(at as u32), held);
            }
        }
    }

    /// Writes `order` on `node`'s primitives, as [`Self::update_order`] may.
    pub(super) fn update_order_of(&mut self, node: StableNodeId, order: usize) {
        for &handle in self.index.range(node_range(node)).map(|(_, handle)| handle) {
            if let Some(held) = &mut self.rows[handle.0 as usize] {
                held.primitive.document_order = order;
            }
        }
    }

    /// Where `node`'s primitives are held.
    pub(super) fn handles_of(
        &self,
        node: StableNodeId,
    ) -> impl Iterator<Item = PrimitiveHandle> + '_ {
        self.index
            .range(node_range(node))
            .map(|(_, &handle)| handle)
    }

    /// `node`'s primitives, in slot order.
    pub(super) fn of_node(
        &self,
        node: StableNodeId,
    ) -> impl Iterator<Item = (&PrimitiveId, &RetainedPrimitive)> {
        self.index
            .range(node_range(node))
            .filter_map(|(id, &handle)| Some((id, self.at(handle)?)))
    }

    /// Every row, by place: in no order a caller may read anything into.
    pub(super) fn iter(&self) -> impl Iterator<Item = (PrimitiveHandle, &RetainedPrimitive)> {
        self.rows
            .iter()
            .enumerate()
            .filter_map(|(at, row)| Some((PrimitiveHandle(at as u32), row.as_ref()?)))
    }

    /// The rows with `bit`, found without reading the others.
    pub(super) fn with_trait(
        &self,
        bit: RowTraits,
    ) -> impl Iterator<Item = (PrimitiveHandle, &RetainedPrimitive)> {
        self.traits
            .iter()
            .enumerate()
            .filter(move |(_, traits)| traits.has(bit))
            .filter_map(|(at, _)| {
                let handle = PrimitiveHandle(at as u32);
                Some((handle, self.at(handle)?))
            })
    }

    pub(super) fn any_with_trait(&self, bit: RowTraits) -> bool {
        self.traits.iter().any(|traits| traits.has(bit))
    }

    /// Whether most places are free, after a page much larger than this one.
    pub(super) fn is_sparse(&self) -> bool {
        self.rows.len() >= Self::SPARSE_FROM && self.len() * 4 < self.rows.len()
    }

    /// Gives the free places back. Every primitive is at another place
    /// afterwards, so whatever holds a handle is derived again: a stamp kept
    /// beside one is not the stamp of what is there now.
    pub(super) fn compact(&mut self) {
        let mut rows = std::mem::take(&mut self.rows);
        let mut kept = Self {
            index: std::mem::take(&mut self.index),
            ..Self::default()
        };
        for handle in kept.index.values_mut() {
            let from = handle.index();
            *handle = PrimitiveHandle(kept.rows.len() as u32);
            kept.nodes.push(self.nodes[from]);
            kept.written.push(self.written[from]);
            kept.traits.push(self.traits[from]);
            kept.rows.push(rows[from].take());
        }
        *self = kept;
    }

    /// The columns say of each place what its row does.
    #[cfg(debug_assertions)]
    pub(super) fn audit(&self) {
        let len = self.rows.len();
        assert!(
            self.nodes.len() == len && self.written.len() == len && self.traits.len() == len,
            "the primitive columns are not of one length"
        );
        assert_eq!(self.index.len() + self.free.len(), len, "a place was lost");
        for (id, &handle) in &self.index {
            let at = handle.index();
            let held = self.rows[at].as_ref().expect("an indexed place is taken");
            assert_eq!(
                held.primitive.id, *id,
                "a primitive is held at another's place"
            );
            assert_eq!(self.nodes[at], held.primitive.node, "{id:?}: node column");
            assert_ne!(self.written[at], 0, "{id:?}: write column");
            assert_eq!(self.traits[at], RowTraits::of(held), "{id:?}: trait column");
        }
        for handle in &self.free {
            let at = handle.index();
            assert!(self.rows[at].is_none() && self.traits[at] == RowTraits::default());
        }
    }
}

fn node_range(node: StableNodeId) -> std::ops::RangeInclusive<PrimitiveId> {
    PrimitiveId { node, slot: 0 }..=PrimitiveId {
        node,
        slot: u64::MAX,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn held(node: u64, slot: u64) -> RetainedPrimitive {
        let node = StableNodeId::new(node).unwrap();
        RetainedPrimitive {
            primitive: ScenePrimitive {
                id: PrimitiveId { node, slot },
                node,
                bounds: SceneRect {
                    x: 0.0,
                    y: 0.0,
                    width: 1.0,
                    height: 1.0,
                },
                transform: AffineTransform::IDENTITY,
                clips: Arc::from(Vec::new()),
                opacity: 1.0,
                z_index: 0,
                document_order: 0,
                outside_own_layer: false,
                kind: ScenePrimitiveKind::Spinner {
                    phase: 0,
                    color: None,
                },
            },
            key: SceneOrderKey::default_for_suppressed(),
            build: 1,
            inherited_clips: 0,
            reproject: PrimitiveReproject::default(),
        }
    }

    #[test]
    fn a_primitive_stays_at_its_place_while_it_is_written_and_lifted() {
        let mut store = PrimitiveStore::default();
        let first = store.insert(held(1, 0));
        let second = store.insert(held(1, 1));
        let (id, written) = (held(1, 0).primitive.id, store.written_at(first));
        store.update(first, |held| held.primitive.outside_own_layer = true);
        assert!(store.traits_at(first).has(RowTraits::OUTSIDE_OWN_LAYER));
        assert_ne!(store.written_at(first), written);
        let written = store.written_at(first);
        let (at, row) = store.lift(&id).unwrap();
        assert!(store.get(&id).is_none());
        store.put_back(at, row);
        assert_eq!(store.handle_of(&id), Some(first));
        assert_ne!(store.written_at(first), written);
        // The order is no draw's business.
        let written = [store.written_at(first), store.written_at(second)];
        store.update_order(|_, held| held.primitive.document_order = 7);
        assert_eq!([store.written_at(first), store.written_at(second)], written);
        #[cfg(debug_assertions)]
        store.audit();
    }

    #[test]
    fn a_place_given_to_another_primitive_does_not_look_like_it_was() {
        let mut store = PrimitiveStore::default();
        let place = store.insert(held(1, 0));
        let written = store.written_at(place);
        assert!(store.remove(&held(1, 0).primitive.id).is_some());
        assert_eq!(store.written_at(place), 0);
        assert_eq!(store.insert(held(2, 0)), place);
        assert_ne!(store.written_at(place), written);
        assert_eq!(store.node_at(place), StableNodeId::new(2).unwrap());
        assert_eq!(store.places(), 1);
    }

    #[test]
    fn a_store_that_held_much_more_gives_the_places_back() {
        let mut store = PrimitiveStore::default();
        let all = PrimitiveStore::SPARSE_FROM as u64;
        for node in 1..=all {
            store.insert(held(node, 0));
        }
        for node in 1..=all - 10 {
            store.remove(&held(node, 0).primitive.id);
        }
        assert!(store.is_sparse());
        let id = held(all, 0).primitive.id;
        let written = store.written_at(store.handle_of(&id).unwrap());
        store.compact();
        assert_eq!((store.len(), store.places()), (10, 10));
        assert_eq!(store.written_at(store.handle_of(&id).unwrap()), written);
        #[cfg(debug_assertions)]
        store.audit();
    }
}
