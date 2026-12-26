-- Custard Fish: paste into ~/.config/hypr/hyprland.lua
--
-- Or let `fsc setup-keys` do it: it writes the keys from [keys] in fsc's
-- settings (Alt+A, Alt+Shift+A) and the window rule into
-- ~/.config/hypr/fsc-keys.lua, and loads that from hyprland.lua.

-- Window mode (ui.surface = "window", the default) -----------------------
-- The popup is a normal window with class dev.fsc.FishsticksAndCustard, so
-- your border, shadow, rounding, blur, opacity and animations all apply.
-- (Its title keeps the rule off the settings window.) Float it, keep it on every workspace, and put it top-centre.
hl.window_rule({
    name  = "fsc-window",
    match = { class = "^(dev\\.fsc\\.FishsticksAndCustard)$", title = "^(Custard Fish)$" },

    float = true,
    pin   = true,
    move  = "(monitor_w*0.5-window_w*0.5) 80",
    -- Optional:
    -- opacity   = "0.92 0.85",     -- active / inactive
    -- animation = "popin 85%",
    -- dim_around = true,
})

-- Layer mode (ui.surface = "layer") ---------------------------------------
-- A corner/edge popup placed by ui.anchor / ui.margin. Layers get no border
-- or shadow from Hyprland, so fsc draws its own shadow; transparency comes
-- from ui.opacity / ui.gradient. fsc asks for blur behind the panel only;
-- ignore_alpha keeps it off the rounded corners on an older Hyprland.
hl.layer_rule({
    name         = "fsc-layer",
    match        = { namespace = "^fsc$" },
    blur         = true,
    ignore_alpha = 0.05,
    animation    = "slide top",     -- or "popin 85%", "fade"
})

-- Keys ---------------------------------------------------------------------
-- ALT+A: type a question (the same keys as [keys] in fsc's settings).
hl.bind("ALT + A", hl.dsp.exec_cmd("fsc type"))
-- ALT+SHIFT+A: hold to talk. A quick tap also works: it listens until you stop talking.
hl.bind("ALT + SHIFT + A", hl.dsp.exec_cmd("fsc listen"))
hl.bind("ALT + SHIFT + A", hl.dsp.exec_cmd("fsc release"), { release = true })
-- ALT+S: pick a part of the screen to ask about.
hl.bind("ALT + S", hl.dsp.exec_cmd("fsc look"))
-- ALT+SHIFT+D: dictate into the app you're in: hold, or tap, talk, and tap again.
hl.bind("ALT + SHIFT + D", hl.dsp.exec_cmd("fsc dictate"))
hl.bind("ALT + SHIFT + D", hl.dsp.exec_cmd("fsc release"), { release = true })
-- ALT+SHIFT+S: read the selected text aloud (again to stop).
hl.bind("ALT + SHIFT + S", hl.dsp.exec_cmd("fsc read"))

-- Autostart: add this line inside your existing hl.on("hyprland.start", ...) block:
--     hl.exec_cmd("fscd")
