-- One reusable component. Only its indicator moves on a value change.
makePerformanceView()
setSize(360, 150)
setBackgroundColour("ff171b23")

local function trim(name, x, color)
    local control = Knob{name, 0, -30, 30, true, bounds = {x + 32, 14, 80, 84}}
    Kontra.canvas({x, 104, 144, 20}, function(g, w, h)
        g.stroke_style = Kontra.rgba(92, 103, 121)
        g.line_width = 2
        g:draw_line(8, h / 2, w - 8, h / 2)
        for i = 0, 4 do
            g:draw_line(8 + i * 32, 5, 8 + i * 32, 15)
        end
    end)
    local dot = Kontra.canvas({x, 106, 16, 16}, function(g, w, h)
        g.fill_style = color
        g:draw_circle(w / 2, h / 2, 6)
    end)
    control.changed = function(self)
        dot.x = x + (self.value + 30) * 128 / 60
    end
    control:changed()
    return control
end

local bass = trim("Low", 18, Kontra.rgba(109, 222, 200))
local treble = trim("High", 198, Kontra.rgba(252, 166, 91))

function onNote(e)
    local amount = if e.note < 60 then bass.value else treble.value
    e.velocity = math.clamp(e.velocity + amount, 1, 127)
    postEvent(e)
end
