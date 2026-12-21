//! Private retained Finance registration for the prepared Work/Finance scheduler.
//! Root remains responsible for real startup, phase admission, activity and close.
use super::*;
use crate::continuation_measurement_contract::ValidatedMeasurementPlan;
use crate::continuation_measurement_ledger::{MeasurementLedger, ReceiptBinding};
use crate::finance::{
    measurement_consumer::{FinancePoll, PreparedFinanceConsumer},
    FinancePanel,
};
use crate::measurement_work_finance_preparation::WorkFinancePreparation;

impl ContinuationShell {
    fn measurement_finance_panel(&self) -> Result<Entity<FinancePanel>, String> {
        if self.disposed
            || self.visibility_unknown
            || !self.window_visible
            || self.route != "finance"
            || self.closing.is_some()
            || self.destination_closing.is_some()
        {
            return Err("Finance measurement route unavailable".into());
        }
        let surface = self
            .attached
            .get("finance")
            .ok_or("Finance measurement panel absent")?;
        if surface.owner_id != "finance" {
            return Err("Finance measurement owner changed".into());
        }
        surface
            .view
            .clone()
            .downcast::<FinancePanel>()
            .map_err(|_| "Finance measurement entity changed".into())
    }
    pub(crate) fn measurement_finance_prepare_first_page(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if !window.is_visible() || !window.is_window_active() {
            return Ok(());
        }
        let panel = self.measurement_finance_panel()?;
        panel.update(cx, |panel, cx| {
            if panel.measurement_prepare_first_page(&self.identity.generation)? { cx.notify(); }
            Ok(())
        })
    }
    pub(crate) fn measurement_finance_start_wait(&self, window: &Window, cx: &App) -> Result<Option<&'static str>, String> {
        if !window.is_visible() || !window.is_window_active() { return Ok(Some("finance-window-inactive")); }
        let panel = self.measurement_finance_panel()?;
        let panel = panel.read(cx);
        Ok((!panel.measurement_prepared_can_attach(&self.identity.generation))
            .then(|| panel.prepared_wait_reason(&self.identity.generation)))
    }
    pub(crate) fn measurement_finance_start_witness(
        &self,
        window: &Window,
        cx: &App,
    ) -> Option<(
        crate::continuation_measurement_ledger::ViewIdentity,
        String,
        u64,
    )> {
        let panel = self.measurement_finance_panel().ok()?;
        let consumer = self.measurement_finance_consumer.as_ref()?;
        if !consumer.owns(&panel) {
            return None;
        }
        consumer.start_witness(window, cx)
    }
    pub(crate) fn measurement_finance_attach_prepared(
        &mut self,
        plan: ValidatedMeasurementPlan,
        preparation: Rc<WorkFinancePreparation>,
        binding: ReceiptBinding,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.measurement_finance_consumer.is_some() {
            return Err("Finance consumer already registered".into());
        }
        let profile = self
            .bindings
            .work_profile
            .as_ref()
            .ok_or("Finance profile owner absent")?;
        if !preparation.owns_profile(profile)
            || binding.owner.generation != self.identity.generation
        {
            return Err("Finance preparation/profile/host owner mismatch".into());
        }
        let panel = self.measurement_finance_panel()?;
        self.measurement_finance_consumer = Some(PreparedFinanceConsumer::attach(
            &panel,
            preparation,
            plan,
            binding,
            cx,
        )?);
        Ok(())
    }
    pub(crate) fn measurement_finance_is_ready(&self, window: &Window, cx: &App) -> bool {
        self.measurement_finance_panel().ok().is_some_and(|panel| {
            self.measurement_finance_consumer
                .as_ref()
                .is_some_and(|consumer| consumer.owns(&panel) && consumer.is_ready(window, cx))
        })
    }
    pub(crate) fn measurement_finance_reveal(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let panel = self.measurement_finance_panel()?;
        let consumer = self
            .measurement_finance_consumer
            .as_mut()
            .ok_or("Finance consumer not registered")?;
        if !consumer.owns(&panel) {
            return Err("Finance registered panel replaced".into());
        }
        consumer.reveal(window, cx)
    }
    pub(crate) fn measurement_finance_poll(
        &mut self,
        now: u64,
        ledger: &mut MeasurementLedger,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<FinancePoll, String> {
        let panel = self.measurement_finance_panel()?;
        let consumer = self
            .measurement_finance_consumer
            .as_mut()
            .ok_or("Finance consumer not registered")?;
        if !consumer.owns(&panel) {
            return Err("Finance registered panel replaced".into());
        }
        consumer.poll(now, ledger, window, cx)
    }
}
