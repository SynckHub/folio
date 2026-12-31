use std::collections::{HashMap, HashSet};

use gpui_kit::{Entity, EntityId};

use crate::{
    explorer::{ImageTab, PropertiesTab},
    fields::FieldsTable,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum TabId {
    Document(EntityId),
    Fields(EntityId),
    Properties(EntityId),
    Image(EntityId, u64),
    /// A sheet of the sheets of a folio, which are one view.
    Sheet(EntityId, u32),
}

impl TabId {
    pub fn document(self) -> Option<EntityId> {
        match self {
            Self::Document(id) | Self::Fields(id) | Self::Properties(id) | Self::Image(id, _) => {
                Some(id)
            }
            Self::Sheet(..) => None,
        }
    }

    /// The document or the sheets that it is of.
    pub fn part(self) -> EntityId {
        match self {
            Self::Sheet(id, _)
            | Self::Document(id)
            | Self::Fields(id)
            | Self::Properties(id)
            | Self::Image(id, _) => id,
        }
    }

    /// The tab it stands beside: what belongs to a document follows its document.
    fn owner(self) -> Self {
        self.document().map_or(self, Self::Document)
    }
}

// Entity IDs keep activation attached to the same tab when its index changes.
pub struct TabSet<T: 'static> {
    /// The documents, in the order of their tabs.
    tabs: Vec<Entity<T>>,
    /// The tabs of documents and sheets.
    order: Vec<TabId>,
    unavailable: HashSet<EntityId>,
    /// Of folios with only sheets: what belongs to them has tabs, and they have none.
    without_tab: HashSet<EntityId>,
    fields: HashMap<EntityId, FieldsTable>,
    properties: HashMap<EntityId, PropertiesTab>,
    images: Vec<(EntityId, u64, ImageTab)>,
    next_image: u64,
    active: Option<TabId>,
    /// The tab that is only looked at, whose place the next one takes.
    peek: Option<TabId>,
}

impl<T> Default for TabSet<T> {
    fn default() -> Self {
        Self {
            tabs: Vec::new(),
            order: Vec::new(),
            unavailable: HashSet::new(),
            without_tab: HashSet::new(),
            fields: HashMap::new(),
            properties: HashMap::new(),
            images: Vec::new(),
            next_image: 0,
            active: None,
            peek: None,
        }
    }
}

impl<T> TabSet<T> {
    pub fn entries(&self) -> &[Entity<T>] {
        &self.tabs
    }

    pub fn active(&self) -> Option<&Entity<T>> {
        self.get(self.active_id()?)
    }

    pub fn active_id(&self) -> Option<EntityId> {
        self.active?
            .document()
            .filter(|&id| !self.is_unavailable(id))
    }

    /// The document or sheet in front, or the last one.
    pub fn session_active(&self) -> Option<TabId> {
        self.active
            .map(TabId::owner)
            .or_else(|| self.order.last().copied())
    }

    pub fn main_order(&self) -> &[TabId] {
        &self.order
    }

    pub fn active_sheet(&self) -> Option<(EntityId, u32)> {
        match self.active {
            Some(TabId::Sheet(book, sheet)) => Some((book, sheet)),
            _ => None,
        }
    }

    pub fn peek(&self) -> Option<TabId> {
        self.peek
    }

    pub fn set_peek(&mut self, tab: TabId) {
        self.peek = Some(tab);
    }

    /// The tab that is only looked at stays.
    pub fn keep(&mut self) {
        self.peek = None;
    }

    /// What is shown of a document that has changed stays.
    pub fn keep_changed(&mut self, id: EntityId) {
        if matches!(self.peek, Some(TabId::Document(of) | TabId::Fields(of) | TabId::Properties(of)) if of == id)
        {
            self.keep();
        }
    }

    pub fn active_tab(&self) -> Option<TabId> {
        self.active
    }

    /// Whether something of a document is in front, and not the document.
    pub fn showing_auxiliary(&self) -> bool {
        self.active.is_some_and(|tab| tab.owner() != tab)
    }

    pub fn order(&self) -> impl Iterator<Item = TabId> {
        self.order.iter().flat_map(|&tab| {
            let of = tab.document();
            let fields = of.filter(|id| self.fields.contains_key(id));
            let properties = of.filter(|id| self.properties.contains_key(id));
            let images = self.images.iter();
            let is_shown = of.is_none_or(|id| !self.without_tab.contains(&id));
            is_shown
                .then_some(tab)
                .into_iter()
                .chain(fields.map(TabId::Fields))
                .chain(properties.map(TabId::Properties))
                .chain(images.filter_map(move |(owner, image, _)| {
                    (Some(*owner) == of).then_some(TabId::Image(*owner, *image))
                }))
        })
    }

    pub fn fields(&self, id: EntityId) -> Option<&FieldsTable> {
        self.fields.get(&id)
    }

    pub fn fields_mut(&mut self, id: EntityId) -> Option<&mut FieldsTable> {
        self.fields.get_mut(&id)
    }

    pub fn open_fields(&mut self, id: EntityId, table: impl FnOnce() -> FieldsTable) {
        self.fields.entry(id).or_insert_with(table);
    }

    pub fn properties(&self, id: EntityId) -> Option<&PropertiesTab> {
        self.properties.get(&id)
    }

    pub fn properties_mut(&mut self, id: EntityId) -> Option<&mut PropertiesTab> {
        self.properties.get_mut(&id)
    }

    pub fn open_properties(&mut self, id: EntityId, properties: PropertiesTab) {
        self.properties.insert(id, properties);
    }

    pub fn image_tab(&self, owner: EntityId, path: &str) -> Option<TabId> {
        self.images.iter().find_map(|(id, key, image)| {
            (*id == owner && image.path == path).then_some(TabId::Image(owner, *key))
        })
    }

    pub fn image(&self, key: u64) -> Option<&ImageTab> {
        self.images
            .iter()
            .find(|(_, id, _)| *id == key)
            .map(|(_, _, image)| image)
    }

    pub fn image_mut(&mut self, key: u64) -> Option<&mut ImageTab> {
        self.images
            .iter_mut()
            .find(|(_, id, _)| *id == key)
            .map(|(_, _, image)| image)
    }

    pub fn open_image(&mut self, owner: EntityId, image: ImageTab) -> TabId {
        let key = self.next_image;
        self.next_image += 1;
        self.images.push((owner, key, image));
        TabId::Image(owner, key)
    }

    pub fn close_auxiliary(&mut self, tab: TabId) {
        match tab {
            TabId::Document(_) | TabId::Sheet(..) => return,
            TabId::Fields(id) => {
                self.fields.remove(&id);
            }
            TabId::Properties(id) => {
                self.properties.remove(&id);
            }
            TabId::Image(_, key) => self.images.retain(|(_, id, _)| *id != key),
        }
        self.forget_peek(tab);
        if self.active == Some(tab) {
            self.active = Some(tab.owner());
        }
    }

    pub fn get(&self, id: EntityId) -> Option<&Entity<T>> {
        self.tabs.iter().find(|tab| tab.entity_id() == id)
    }

    pub fn push(&mut self, tab: Entity<T>) {
        if self.get(tab.entity_id()).is_none() {
            self.order.push(TabId::Document(tab.entity_id()));
            self.tabs.push(tab);
        }
    }

    pub fn push_unavailable(&mut self, tab: Entity<T>) {
        self.unavailable.insert(tab.entity_id());
        self.push(tab);
    }

    pub fn push_without_tab(&mut self, tab: Entity<T>) {
        self.without_tab.insert(tab.entity_id());
        self.push(tab);
    }

    /// What has no tab, if this is the last one of what belongs to it.
    pub fn is_last_of(&self, tab: TabId) -> Option<EntityId> {
        let id = tab.document().filter(|id| self.without_tab.contains(id))?;
        let mut tabs = self.order().filter(|open| open.document() == Some(id));
        (tabs.next() == Some(tab) && tabs.next().is_none()).then_some(id)
    }

    /// The first tab of what belongs to a document.
    pub fn first_of(&self, id: EntityId) -> Option<TabId> {
        self.order().find(|open| open.document() == Some(id))
    }

    pub fn is_unavailable(&self, id: EntityId) -> bool {
        self.unavailable.contains(&id)
    }

    pub fn showing_unavailable(&self) -> bool {
        self.active.is_some_and(|tab| self.is_unavailable_tab(tab))
    }

    pub fn is_unavailable_tab(&self, tab: TabId) -> bool {
        matches!(tab, TabId::Document(id) if self.is_unavailable(id))
    }

    pub fn activate(&mut self, tab: TabId) -> bool {
        let exists = match tab {
            TabId::Document(id) => self.get(id).is_some(),
            TabId::Fields(id) => self.fields.contains_key(&id),
            TabId::Properties(id) => self.properties.contains_key(&id),
            TabId::Image(id, key) => self
                .images
                .iter()
                .any(|(owner, image, _)| *owner == id && *image == key),
            TabId::Sheet(..) => self.order.contains(&tab),
        };
        if exists {
            self.active = Some(tab);
        }
        exists
    }

    pub fn neighbor(&self, forward: bool) -> Option<TabId> {
        let tabs: Vec<_> = self.order().collect();
        let active = tabs.iter().position(|tab| Some(*tab) == self.active)?;
        let step = if forward { 1 } else { tabs.len() - 1 };
        Some(tabs[(active + step) % tabs.len()])
    }

    pub fn move_to(&mut self, from: TabId, to: TabId) -> bool {
        let place = |tab: TabId| self.order.iter().position(|open| *open == tab.owner());
        let (Some(from), Some(to)) = (place(from), place(to)) else {
            return false;
        };
        let tab = self.order.remove(from);
        self.order.insert(to, tab);
        self.sort_documents();
        from != to
    }

    fn sort_documents(&mut self) {
        let order = &self.order;
        self.tabs.sort_by_key(|tab| {
            let id = TabId::Document(tab.entity_id());
            order.iter().position(|open| *open == id)
        });
    }

    pub fn remove(&mut self, id: EntityId) -> Option<Entity<T>> {
        let index = self.tabs.iter().position(|tab| tab.entity_id() == id)?;
        let tab = self.tabs.remove(index);
        self.unavailable.remove(&id);
        self.without_tab.remove(&id);
        self.fields.remove(&id);
        self.properties.remove(&id);
        self.images.retain(|(owner, _, _)| *owner != id);
        self.close(TabId::Document(id));
        Some(tab)
    }

    /// Takes the tab of a document or a sheet away. The one that comes in its
    /// place is in front then.
    fn close(&mut self, tab: TabId) {
        let Some(place) = self.order.iter().position(|open| *open == tab) else {
            return;
        };
        self.order.remove(place);
        self.forget_peek(tab);
        if self.active.map(TabId::owner) == Some(tab) {
            self.active = self.order.get(place).or(self.order.last()).copied();
        }
    }

    fn forget_peek(&mut self, tab: TabId) {
        self.peek = self.peek.filter(|peek| *peek != tab && peek.owner() != tab);
    }

    pub fn close_sheet(&mut self, book: EntityId, sheet: u32) {
        self.close(TabId::Sheet(book, sheet));
    }

    /// The sheets of a book that are open.
    pub fn sheets_of(&self, book: EntityId) -> impl Iterator<Item = u32> {
        self.order.iter().filter_map(move |tab| match tab {
            TabId::Sheet(of, sheet) if *of == book => Some(*sheet),
            _ => None,
        })
    }

    pub fn open_sheet(&mut self, book: EntityId, sheet: u32) -> TabId {
        let tab = TabId::Sheet(book, sheet);
        if !self.order.contains(&tab) {
            self.order.push(tab);
        }
        tab
    }

    /// One sheet comes in the place of another one that is gone.
    pub fn replace_sheet(&mut self, book: EntityId, gone: u32, sheet: u32) {
        let (gone, new) = (TabId::Sheet(book, gone), TabId::Sheet(book, sheet));
        if self.order.contains(&new) {
            self.close(gone);
        } else if let Some(tab) = self.order.iter_mut().find(|tab| **tab == gone) {
            *tab = new;
            self.peek = self.peek.map(|peek| if peek == gone { new } else { peek });
            if self.active == Some(gone) {
                self.active = Some(new);
            }
        }
    }
}
