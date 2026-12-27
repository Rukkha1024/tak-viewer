//! Panel controls, layout tabs, hidden views and new windows.
pub(in crate::app) mod controller;
pub(in crate::app) mod hidden_work;
pub(in crate::app) mod live_view;
pub(in crate::app) mod live_busy;
mod agent;
pub(crate) use agent::controls::catalog as control_catalog;
pub(in crate::app) use agent::LiveOpen;
pub(in crate::app) mod panel_bar;
pub(in crate::app) mod panes;
pub(crate) mod tab_shot;
pub(in crate::app) mod tabs;
pub(in crate::app) mod view_walk;
pub(in crate::app) mod window_launch;
