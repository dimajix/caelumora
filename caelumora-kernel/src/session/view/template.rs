//! A session template as a viewer reached it (`TemplateView`): one they may read.

use super::{EntityView, Views};
use async_trait::async_trait;
use caelumora_api::reader::ViewResult;
use caelumora_domain::template::SessionTemplate;
use caelumora_store::EntityStore;

/// The node of a session template the viewer may read.
#[derive(Clone)]
pub struct TemplateView {
    views: Views,
    template: SessionTemplate,
}

#[async_trait]
impl EntityView for TemplateView {
    type Entity = SessionTemplate;

    fn store(views: &Views) -> ViewResult<&dyn EntityStore<SessionTemplate>> {
        Ok(views.stores().session_templates.as_ref())
    }

    async fn of(views: Views, template: SessionTemplate) -> Self {
        Self { views, template }
    }

    fn views(&self) -> &Views {
        &self.views
    }

    fn entity(&self) -> &SessionTemplate {
        &self.template
    }
}
