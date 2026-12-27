//! The plugin's connectors.

use std::sync::Arc;

use ext::{ConnectionTestForm, Connector};
use plugin_abi::args::{Args, Fault, Pack};
use plugin_abi::contract::{
    CONNECTOR_CHECKS, CONNECTOR_CONNECT, CONNECTOR_DISCONNECT, CONNECTOR_IS_CONNECTED,
    CONNECTOR_REACT, CONNECTOR_SCHEMA, CONNECTOR_TEST, CONNECTOR_UPDATE, Call,
};
use plugin_abi::link::{Link, Object, Started};

pub(crate) struct Connects(Arc<dyn Connector>);

impl Connects {
    /// `connector` behind the handle `number`, which Rick hears of when a
    /// connection was opened or closed.
    pub(crate) fn behind(
        link: &Arc<Link>,
        number: u64,
        connector: Arc<dyn Connector>,
    ) -> Arc<dyn Object> {
        let link = Arc::clone(link);
        connector.on_change(Arc::new(move || link.changed(number)));
        Arc::new(Self(connector))
    }
}

impl Object for Connects {
    fn call(
        &self,
        call: &'static Call,
        mut args: Args<'_>,
        answer: &mut Pack<'_>,
    ) -> Result<(), Fault> {
        if call.name == CONNECTOR_SCHEMA.name {
            answer.connection_schema(&self.0.schema());
        } else if call.name == CONNECTOR_UPDATE.name {
            self.0.update(args.connections("connections")?);
        } else if call.name == CONNECTOR_DISCONNECT.name {
            self.0.disconnect(args.some_text("name")?);
        } else if call.name == CONNECTOR_IS_CONNECTED.name {
            answer.bool("yes", self.0.is_connected(args.some_text("name")?));
        } else if call.name == CONNECTOR_REACT.name {
            answer.connection_reaction(args.connection_form(|form| self.0.react(form))?);
        } else if call.name == CONNECTOR_CHECKS.name {
            answer.texts("labels", self.0.checks());
        } else {
            return Err(Fault::UnknownCall);
        }
        Ok(())
    }

    fn start(
        &self,
        call: &'static Call,
        mut args: Args<'_>,
        _: &mut Pack<'_>,
        started: Started,
    ) -> Result<(), Fault> {
        let connector = Arc::clone(&self.0);
        if call.name == CONNECTOR_CONNECT.name {
            let name = args.some_text("name")?.to_owned();
            let connected = async move { connector.connect(&name).await };
            started.answer_with(connected, |_, ()| {});
        } else if call.name == CONNECTOR_TEST.name {
            let name = args.text("name").map(str::to_owned);
            let values = args.field_texts("values")?;
            let cancel = started.cancel().clone();
            let test = async move {
                let form = ConnectionTestForm {
                    name: name.as_deref(),
                    values: &values,
                };
                Ok(connector.test(&form, &cancel).await)
            };
            started.answer_to_the_end(test, |end, test| {
                end.connection_test(test);
            });
        } else {
            return Err(Fault::UnknownCall);
        }
        Ok(())
    }
}
