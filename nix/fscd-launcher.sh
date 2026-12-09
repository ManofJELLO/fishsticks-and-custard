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
exec "@target@" "$@"
