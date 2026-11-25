# Requirements: Autonomous ambient life, wardrobe and fashion preferences

Agent-selected activities executed locally, schedules, inference limits, offline and power policies; outfits with human override.

EARS notation. Each requirement has measurable acceptance criteria and a traceable test.

| ID | Requirement | Acceptance criteria | Verified by |
|---|---|---|---|
| ALF-1 | While no human interacts, the system shall keep each creature performing activities chosen from the activity catalog. | Scheduler assigns an activity within one cloud/local interval; software badges change activity every 15-45 s ±20 %. | local_delay_respects_bounds_frequency_and_is_reproducible; browser check |
| ALF-2 | The model shall choose only high-level activities and shall never be invoked per animation frame. | One `start_ambient_activity` per turn; live demo: 9 model turns for the complete 15 steps. | strands_selects_an_activity_through_a_tool_call; live demo |
| ALF-3 | Where the model cannot be used (cloud disabled, offline mode, cap reached, timeout, error, narration without a tool call), the system shall choose the activity by deterministic rules and label the source. | Activity source offline; `fallback_reason` set; no model call after cap. | a_model_that_only_narrates_...; inference_caps_and_the_presenter_kill_switch_...; a_failing_model_never_breaks_the_experience |
| ALF-4 | The system shall enforce per-device hourly and global per-minute inference caps and a presenter kill switch. | Fourth call with cap 3 denied; window slides after 1 h; kill switch denies immediately. | inference_budget_and_presenter_kill_switch |
| ALF-5 | The system shall only offer activities consistent with the creature's state. | No waving without a creature nearby, no waiting without friends, no admiring without a Genesis item, no engine-only activities for the model. | local_activity_choice_is_honest_...; the_model_cannot_pick_an_engine_only_... |
| ALF-6 | When a human equips an item, the system shall lock the outfit against agent changes for `outfit_lock_s` unless the human clears it. | Agent equip denied inside the lock, allowed after; human can clear. | agent_cannot_override_a_human_outfit_choice |
| ALF-7 | The system shall derive fashion preferences deterministically from personality and serial, and agents shall be able to choose an event outfit, compliment, recommend matching items, and propose exchanges. | best_outfit stable across calls; Byte picks the helmet for `adventure`; compliments need the item to be worn and are not repeated. | fashion_is_deterministic_...; compliments_and_recommendations_... |
| ALF-8 | An item exchange shall move nothing until both owners approve; agents and presenters shall not be able to approve; bound items shall not be exchangeable. | One approval: no movement; agent/presenter approval: Unauthorized; crown: Denied. | exchanges_need_both_human_approvals_...; owner_wardrobe_beats_the_agent_... |
| ALF-9 | While idle, the badge shall dim after 60 s and turn the screen off after 180 s, halving both when battery is low. | Power state table. | firmware test_delay_and_power |
| ALF-10 | The system shall let a presenter configure activity frequency and disable autonomous cloud calls, push the policy to every badge, and clamp values. | min 1 → 5, max 99999 → 1200, jitter 200 → 50; SET_POLICY queued. | config_is_clamped_and_pushed_to_devices |
