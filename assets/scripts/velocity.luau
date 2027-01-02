setBackgroundColour("ff171b23")
local low = Kontra.knob("Low", {min = -30, max = 30, integer = true})
local high = Kontra.knob("High", {min = -30, max = 30, integer = true, color = Kontra.rgba(252, 166, 91)})

function onNote(e)
    local trim = if e.note < 60 then low.value else high.value
    e.velocity = math.clamp(e.velocity + trim, 1, 127)
    postEvent(e)
end
