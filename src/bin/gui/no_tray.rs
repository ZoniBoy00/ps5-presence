//! For systems without a tray, where closing the window quits.

use std::sync::mpsc::Sender;

use eframe::egui;
use ps5_presence::activity::Game;
use semver::Version;

use crate::Request;

pub struct Tray;

impl Tray {
    pub fn new(_: &egui::Context, _: Sender<Request>) -> Option<Self> {
        None
    }

    pub fn describe(&mut self, _: Option<&Game>) {}

    pub fn offer(&mut self, _: Option<&Version>) {}
}
