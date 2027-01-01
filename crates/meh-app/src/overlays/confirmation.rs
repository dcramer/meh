use super::{Overlay, permission::Review};
use crate::shell::Shell;
use gpui_kit::{Context, Point, Window};
use std::{
    cell::Cell,
    time::{Duration, Instant},
};

const TOO_SOON_TO_HAVE_READ: Duration = Duration::from_millis(600);

pub struct Confirmation {
    pub opened: usize,
    pub revision: usize,
    pub(super) review: Option<Review>,
    pub(super) read_first: Option<ReadingTime>,
    pub trouble: Option<String>,
    pub waits: bool,
}

impl Confirmation {
    pub fn new(opened: usize) -> Self {
        Self {
            opened,
            revision: 0,
            review: None,
            read_first: None,
            trouble: None,
            waits: false,
        }
    }

    pub fn is_ready(&self) -> bool {
        let review = self.review.as_ref();
        !self.waits && review.is_none_or(|its| its.has_a_yes() || its.has_failed())
    }

    pub fn is_review(&self) -> bool {
        self.review.is_some()
    }

    pub fn is_shown(&self) -> bool {
        self.review.as_ref().is_none_or(Review::can_approve)
    }

    pub fn has_failed(&self) -> bool {
        self.review.as_ref().is_some_and(Review::has_failed)
    }

    pub fn has_to_be_read(&self) -> bool {
        self.read_first.is_some()
    }

    pub fn just_opened(&self) -> bool {
        let reading = self.read_first.as_ref();
        reading.is_some_and(ReadingTime::is_too_short)
    }

    pub fn is_drawn(&self) {
        if let Some(reading) = &self.read_first {
            reading.is_drawn();
        }
    }

    pub fn starts_reading(&mut self) {
        self.read_first = Some(ReadingTime::default());
        self.revision = self.revision.wrapping_add(1);
    }

    #[cfg(all(test, target_os = "linux"))]
    pub fn finish_reading_for_test(&mut self) {
        if let Some(read) = &self.read_first {
            read.drawn
                .set(Some(Instant::now() - Duration::from_secs(2)));
        }
    }

    #[cfg(all(test, target_os = "linux"))]
    pub fn still_reading_for_test(&mut self) {
        if let Some(read) = &self.read_first {
            read.drawn
                .set(Some(Instant::now() + Duration::from_secs(60)));
        }
    }

    pub fn agree(&self, button: String) -> Option<String> {
        match &self.review {
            Some(review) if review.has_failed() => Some("Try again".to_owned()),
            Some(review) if review.is_carrying_out() => Some(button),
            Some(review) if review.is_connect() => review.connect_button(),
            Some(review) if !review.can_approve() => None,
            _ => Some(button),
        }
    }

    pub fn is_over(&self) -> bool {
        self.review.as_ref().is_some_and(Review::is_over)
    }
}

#[derive(Default)]
pub(super) struct ReadingTime {
    pub(super) drawn: Cell<Option<Instant>>,
}

impl ReadingTime {
    fn is_drawn(&self) {
        if self.drawn.get().is_none() {
            self.drawn.set(Some(Instant::now()));
        }
    }

    fn is_too_short(&self) -> bool {
        let drawn = self.drawn.get();
        drawn.is_none_or(|drawn| drawn.elapsed() < TOO_SOON_TO_HAVE_READ)
    }
}

impl Overlay {
    pub fn confirmation(&self) -> Option<&Confirmation> {
        match self {
            Self::Dialog(dialog) => Some(&dialog.confirmation),
            Self::Skill(dialog) => Some(&dialog.confirmation),
            Self::List(_) | Self::Notifications(_) | Self::Overview(_) | Self::Icons(_) => None,
        }
    }

    pub fn confirmation_mut(&mut self) -> Option<&mut Confirmation> {
        match self {
            Self::Dialog(dialog) => Some(&mut dialog.confirmation),
            Self::Skill(dialog) => Some(&mut dialog.confirmation),
            Self::List(_) | Self::Notifications(_) | Self::Overview(_) | Self::Icons(_) => None,
        }
    }

    pub(super) fn needs_a_new_look(&mut self) {
        match self {
            Self::Dialog(dialog) => dialog.scroll.set_offset(Point::default()),
            Self::Skill(dialog) => dialog.text.set_offset(Point::default()),
            Self::List(_) | Self::Notifications(_) | Self::Overview(_) | Self::Icons(_) => {}
        }
        if let Some(confirmation) = self.confirmation_mut() {
            confirmation.starts_reading();
        }
    }
}

impl Shell {
    pub fn is_confirming(&self) -> bool {
        match &self.over {
            Some(Overlay::Dialog(_)) => true,
            Some(Overlay::Skill(dialog)) => dialog.confirmation.has_to_be_read(),
            _ => false,
        }
    }

    pub fn has_just_opened_over(&self) -> bool {
        let its = self.over.as_ref().and_then(Overlay::confirmation);
        its.is_some_and(Confirmation::just_opened)
    }

    pub fn dismiss_once_read(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.has_just_opened_over() {
            self.dismiss(window, cx);
        }
    }

    pub fn has_to_be_read_first(&mut self) {
        if let Some(its) = self.over.as_mut().and_then(Overlay::confirmation_mut) {
            its.starts_reading();
        }
    }

    pub fn has_to_be_read_again(&mut self) {
        let its = self.over.as_mut().and_then(Overlay::confirmation_mut);
        if let Some(its) = its.filter(|its| its.has_to_be_read()) {
            its.starts_reading();
        }
    }
}
