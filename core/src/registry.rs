//! [`TypeRegistry`]: all component types known to a project – from the core,
//! the active UI backend and the loaded packs – plus backend-specific extra
//! properties for existing types.

use std::collections::BTreeMap;

use crate::backend::BackendDescriptor;
use crate::component_type::{CodegenSpec, ComponentType, FieldSpec, ListSpec};
use crate::error::ModelError;
use crate::property::PropertyDef;
use crate::type_ref::TypeRef;

#[derive(Debug, Clone, Default)]
pub struct TypeRegistry {
    types: BTreeMap<TypeRef, ComponentType>,
    /// (backend, type) → extra properties this backend adds to the type.
    extensions: BTreeMap<(String, TypeRef), Vec<PropertyDef>>,
    /// (backend, type) → how this backend generates code for the type
    /// (e.g. egui's code for `core/Button`).
    codegen: BTreeMap<(String, TypeRef), CodegenSpec>,
    /// (backend, type) → how this backend fills a list widget of the core
    /// (e.g. its code for `core/ImageScrollBox`).
    lists: BTreeMap<(String, TypeRef), ListSpec>,
    /// (backend, type) → how this backend puts a value into a bindable
    /// widget (`set` of [`FieldSpec`]), e.g. its code for `core/Edit`.
    fields: BTreeMap<(String, TypeRef), String>,
    backends: BTreeMap<String, BackendDescriptor>,
}

impl TypeRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// A registry with the common widget core ([`crate::builtin`]).
    pub fn with_builtins() -> Self {
        let mut registry = Self::new();
        for ty in crate::builtin::types() {
            registry.register(ty).expect("built-in types are unique");
        }
        registry
    }

    /// Registers a type; its [`TypeRef`] must be unique.
    pub fn register(&mut self, ty: ComponentType) -> Result<(), ModelError> {
        if self.types.contains_key(&ty.type_ref) {
            return Err(ModelError::DuplicateType(ty.type_ref));
        }
        self.types.insert(ty.type_ref.clone(), ty);
        Ok(())
    }

    /// Adds backend-specific properties to an existing type (e.g. the egui
    /// backend adds `sense` to `core/Button`). They apply only to projects
    /// using that backend.
    pub fn extend(
        &mut self,
        backend: impl Into<String>,
        type_ref: &TypeRef,
        properties: impl IntoIterator<Item = PropertyDef>,
    ) -> Result<(), ModelError> {
        if !self.types.contains_key(type_ref) {
            return Err(ModelError::UnknownType(type_ref.clone()));
        }
        let backend = backend.into();
        let entry = self
            .extensions
            .entry((backend.clone(), type_ref.clone()))
            .or_default();
        entry.extend(
            properties
                .into_iter()
                .map(|p| p.for_backend(backend.clone())),
        );
        Ok(())
    }

    /// Sets how `backend` generates code for an existing type (usually a
    /// core widget). Replaces an earlier spec of the same backend.
    pub fn extend_codegen(
        &mut self,
        backend: impl Into<String>,
        type_ref: &TypeRef,
        spec: CodegenSpec,
    ) -> Result<(), ModelError> {
        if !self.types.contains_key(type_ref) {
            return Err(ModelError::UnknownType(type_ref.clone()));
        }
        self.codegen
            .insert((backend.into(), type_ref.clone()), spec);
        Ok(())
    }

    /// The code generation of `type_ref` under `backend`: the backend's
    /// extension, else the type's own.
    pub fn codegen(&self, type_ref: &TypeRef, backend: &str) -> Option<&CodegenSpec> {
        self.codegen
            .get(&(backend.to_owned(), type_ref.clone()))
            .or_else(|| self.types.get(type_ref)?.codegen.as_ref())
    }

    /// Sets how `backend` fills an existing list widget from a data source
    /// (usually a core widget). Replaces an earlier spec of the same backend.
    pub fn extend_list(
        &mut self,
        backend: impl Into<String>,
        type_ref: &TypeRef,
        spec: ListSpec,
    ) -> Result<(), ModelError> {
        if !self.types.contains_key(type_ref) {
            return Err(ModelError::UnknownType(type_ref.clone()));
        }
        self.lists.insert((backend.into(), type_ref.clone()), spec);
        Ok(())
    }

    /// Sets how `backend` puts a value into a bindable widget (the `set`
    /// template of its [`FieldSpec`]).
    pub fn extend_field(
        &mut self,
        backend: impl Into<String>,
        type_ref: &TypeRef,
        set: String,
    ) -> Result<(), ModelError> {
        if !self.types.contains_key(type_ref) {
            return Err(ModelError::UnknownType(type_ref.clone()));
        }
        self.fields.insert((backend.into(), type_ref.clone()), set);
        Ok(())
    }

    /// How `type_ref` is bound to a data set column under `backend`: the
    /// type's [`FieldSpec`] with the backend's `set` (`None` if the type is
    /// not bindable or the backend gives no `set`).
    pub fn field(&self, type_ref: &TypeRef, backend: &str) -> Option<FieldSpec> {
        let mut spec = self.types.get(type_ref)?.field.clone()?;
        if let Some(set) = self.fields.get(&(backend.to_owned(), type_ref.clone())) {
            spec.set = set.clone();
        }
        (!spec.set.trim().is_empty()).then_some(spec)
    }

    /// How `type_ref` is filled from a data source under `backend`: the
    /// backend's extension, else the type's own (`None` for a type without
    /// a usable list spec, e.g. a core list widget the backend left out).
    pub fn list(&self, type_ref: &TypeRef, backend: &str) -> Option<&ListSpec> {
        self.lists
            .get(&(backend.to_owned(), type_ref.clone()))
            .or_else(|| self.types.get(type_ref)?.list.as_ref())
            .filter(|l| !l.set_items.trim().is_empty())
    }

    /// Registers a UI backend; its name must be unique.
    pub fn register_backend(&mut self, backend: BackendDescriptor) -> Result<(), ModelError> {
        if self.backends.contains_key(&backend.name) {
            return Err(ModelError::DuplicateBackend(backend.name));
        }
        self.backends.insert(backend.name.clone(), backend);
        Ok(())
    }

    pub fn backend(&self, name: &str) -> Option<&BackendDescriptor> {
        self.backends.get(name)
    }

    pub fn backends(&self) -> impl Iterator<Item = &BackendDescriptor> {
        self.backends.values()
    }

    pub fn get(&self, type_ref: &TypeRef) -> Option<&ComponentType> {
        self.types.get(type_ref)
    }

    pub fn types(&self) -> impl Iterator<Item = &ComponentType> {
        self.types.values()
    }

    pub fn len(&self) -> usize {
        self.types.len()
    }

    pub fn is_empty(&self) -> bool {
        self.types.is_empty()
    }

    /// All properties an instance of `type_ref` has under `backend`: the
    /// type's own (except those reserved for other backends) plus the
    /// backend's extensions.
    pub fn property_defs(&self, type_ref: &TypeRef, backend: &str) -> Vec<&PropertyDef> {
        let own = self
            .types
            .get(type_ref)
            .into_iter()
            .flat_map(|t| &t.properties)
            .filter(|p| p.backend.as_deref().is_none_or(|b| b == backend));
        let extra = self
            .extensions
            .get(&(backend.to_owned(), type_ref.clone()))
            .into_iter()
            .flatten();
        let mut defs: Vec<&PropertyDef> = own.chain(extra).collect();
        // Eigenschaften, die das Backend jedem Widget gibt (eigene gehen vor).
        if self.types.get(type_ref).is_some_and(|t| t.kind.is_widget())
            && let Some(b) = self.backends.get(backend)
        {
            for def in &b.widget_properties {
                if !defs.iter().any(|d| d.name == def.name) {
                    defs.push(def);
                }
            }
        }
        defs
    }

    /// All events an instance of `type_ref` has under `backend`: the type's
    /// own plus those the backend gives every widget.
    pub fn event_defs(&self, type_ref: &TypeRef, backend: &str) -> Vec<&crate::EventDef> {
        let Some(ty) = self.types.get(type_ref) else {
            return Vec::new();
        };
        let mut defs: Vec<&crate::EventDef> = ty.events.iter().collect();
        if ty.kind.is_widget()
            && let Some(b) = self.backends.get(backend)
        {
            for def in &b.widget_events {
                if !defs.iter().any(|d| d.name == def.name) {
                    defs.push(def);
                }
            }
        }
        defs
    }

    /// Looks up one event of `type_ref` under `backend`.
    pub fn event_def(
        &self,
        type_ref: &TypeRef,
        backend: &str,
        name: &str,
    ) -> Option<&crate::EventDef> {
        self.event_defs(type_ref, backend)
            .into_iter()
            .find(|e| e.name == name)
    }

    /// Looks up one property of `type_ref` under `backend`.
    pub fn property_def(
        &self,
        type_ref: &TypeRef,
        backend: &str,
        name: &str,
    ) -> Option<&PropertyDef> {
        self.property_defs(type_ref, backend)
            .into_iter()
            .find(|p| p.name == name)
    }

    /// The backend a property is reserved for, if it exists on `type_ref`
    /// only for another backend (for helpful messages).
    pub fn property_backend(&self, type_ref: &TypeRef, name: &str) -> Option<String> {
        let own = self
            .types
            .get(type_ref)
            .into_iter()
            .flat_map(|t| &t.properties);
        let extended = self
            .extensions
            .iter()
            .filter(|((_, t), _)| t == type_ref)
            .flat_map(|(_, props)| props);
        own.chain(extended)
            .filter(|p| p.name == name)
            .find_map(|p| p.backend.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::value::PropertyType;

    #[test]
    fn extensions_apply_per_backend() {
        let mut registry = TypeRegistry::with_builtins();
        let button = crate::builtin::button();
        registry
            .extend(
                "egui",
                &button,
                [PropertyDef::new("sense", PropertyType::Text, "click")],
            )
            .unwrap();
        assert!(registry.property_def(&button, "egui", "sense").is_some());
        assert!(registry.property_def(&button, "slint", "sense").is_none());
        assert_eq!(
            registry.property_backend(&button, "sense").as_deref(),
            Some("egui")
        );
        assert!(registry.property_def(&button, "slint", "caption").is_some());
        assert!(registry.extend("egui", &TypeRef::core("Nope"), []).is_err());
        assert!(
            registry
                .register(crate::builtin::types().remove(0))
                .is_err()
        );
    }
}
