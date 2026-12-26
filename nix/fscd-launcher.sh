#!@shell@
# fscd, as the Nix package starts it. Qt's wrapper (next) sets these for
# fscd's own Qt, ALSA and voice. Note what each was first, so fscd can give
# the programs it starts (the agent, apps opened from the tray, notify-send)
# the environment as it was (fsc_core::own_env::adopt_launcher_notes).
FSC_SAVED_VARS="@vars@"
export FSC_SAVED_VARS
for v in $FSC_SAVED_VARS; do
    if [ -n "${!v+set}" ]; then
        export "FSC_BEFORE_$v=${!v}"
    else
        unset "FSC_BEFORE_$v"
    fi
done
# For a restart (fsc restart), which has to begin here again. As it was
# called: through a profile's link, that is a newer version after an update.
export FSC_LAUNCHER="$0"
exec "@target@" "$@"
