// Copyright © SixtyFPS GmbH <info@slint.dev>
// SPDX-License-Identifier: GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0

// cSpell: ignore GETCLIENTAREAANIMATION SETTINGCHANGE

//! Windows settings that the backend mirrors into the `SlintContext`.

use i_slint_core::MotionPreference;

/// Membrane: always reduced, so a Flickable (ListView, ScrollView) jumps by each wheel notch
/// in one frame instead of animating it over many; with the software renderer every
/// animation frame redraws the whole list, which looked choppy. Slint uses the motion
/// preference only for that. (Upstream reads Settings > Accessibility > Visual effects >
/// Animation effects here.)
pub fn motion_preference() -> MotionPreference {
    MotionPreference::Reduced
}
