//! Demo data for the Tools screens: the simulator answers the tool commands with these events, and the offscreen
//! screenshots (`render_tools`) show every screen with them. Nothing here talks to a service.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

use anyhow::Result;
use slint::platform::software_renderer::MinimalSoftwareWindow;
use slint::ComponentHandle;

use super::tools::{Out, Runner, ToolsUi};
use super::{daily, render_to_png, MainWindow, Pack, Tools};
use crate::bus::{AlarmView, Command, Event};
use crate::services::musicsync::LibraryInfo;
use crate::services::offline_ai::OfflineAiInfo;
use crate::services::schooltypes::{
    CalendarProposal, CarryView, ExamBundle, HubBlock, HubChip, HubScreen, LectureView, NoteBrief,
    Phrase, SchoolView, StudyOverview, TripCard,
};
use crate::services::tooltypes::*;

mod backend;
mod data;
mod scenes;
mod school_demo;

pub use self::{backend::*, data::*, scenes::*, school_demo::*};
