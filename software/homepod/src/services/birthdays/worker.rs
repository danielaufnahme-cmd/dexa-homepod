//! The daily task that sends the due nudges.

pub fn spawn(st: std::sync::Arc<crate::services::ServiceState>, rt: &tokio::runtime::Handle) {
    rt.spawn(async move {
        loop {
            let today = chrono::Local::now().date_naive();
            for n in st.daily.birthdays.take_due(today) {
                crate::services::daily::alert_owner(&st, "info", &n.title, &n.text);
            }
            tokio::time::sleep(std::time::Duration::from_secs(3600)).await;
        }
    });
}
