-- Vector decoration and moving parts use the same widget geometry and
-- revision tracking as standard controls. Only plain paths reach the renderer.
Kontra = {}

local function finite(x)
	return type(x) == "number" and math.abs(x) < math.huge
end

function Kontra.rgba(r, g, b, a)
	a = a or 1
	assert(finite(r) and finite(g) and finite(b) and finite(a)
		and r >= 0 and r <= 255 and g >= 0 and g <= 255 and b >= 0 and b <= 255
		and a >= 0 and a <= 1, "expected RGB in 0..255 and alpha in 0..1")
	return { __color = true, r = r, g = g, b = b, a = a }
end

function Kontra.canvas(bounds, draw)
	assert(building_ui, "create canvases while loading the script")
	local x, y, w, h = table.unpack(bounds)
	assert(finite(x) and finite(y) and finite(w) and finite(h) and w > 0 and h > 0,
		"expected finite canvas bounds {x, y, width, height} with positive size")
	local p = painter()
	draw(p, w, h)
	assert(#p.__path == 0, "finish the canvas path with draw_path()")
	assert(#p.__out > 0, "canvas did not draw any paths")
	for _, item in ipairs(p.__out) do
		assert(item.path[1] and item.path[1][1] == "M", "begin each canvas path with move_to")
		assert(item.fill or item.stroke, "set fill_style or stroke_style with Kontra.rgba")
		assert(not item.stroke or (finite(item.width) and item.width > 0), "expected positive line_width")
		local drawable = false
		for _, seg in ipairs(item.path) do
			drawable = drawable or seg[1] == "L" or seg[1] == "C"
			local n = seg[1] == "C" and 7 or seg[1] == "Z" and 1 or 3
			for i = 2, n do
				assert(finite(seg[i]), "expected finite canvas coordinates")
			end
		end
		assert(drawable, "expected a line or curve in each path")
	end
	return widget("Canvas", { bounds = bounds, __paints = p.__out,
		interceptsMouseClicks = false, persistent = false })
end

-- Auto-flow controls share one panel. Each thumb moves independently of the
-- printed scale and the user's changed callback.
local controls = 0
function Kontra.knob(name, opts)
	assert(building_ui, "create knobs while loading the script")
	assert(type(name) == "string" and #name > 0, "give the knob a name")
	opts = opts or {}
	local lo, hi = opts.min or 0, opts.max or 1
	assert(finite(lo) and finite(hi) and hi > lo and finite(hi - lo), "expected finite min < max")
	local value = opts.value
	if value == nil then value = math.clamp(0, lo, hi) end
	assert(finite(value) and value >= lo and value <= hi, "expected min <= value <= max")
	local x, y = 18 + (controls % 4) * 180, 12 + math.floor(controls / 4) * 134
	controls += 1
	makePerformanceView()
	setSize(math.min(controls, 4) * 180, y + 132)
	local knob = Knob{name, value, lo, hi, opts.integer == true, bounds = {x + 32, y, 80, 80}}
	Kontra.canvas({x, y + 88, 144, 20}, function(g)
		g.stroke_style = Kontra.rgba(109, 121, 138)
		g.line_width = 2
		g:draw_line(8, 10, 136, 10)
		for i = 0, 4 do
			g:draw_line(8 + i * 32, 5, 8 + i * 32, 15)
		end
	end)
	local dot = Kontra.canvas({x, y + 90, 16, 16}, function(g)
		g.fill_style = opts.color or Kontra.rgba(109, 222, 200)
		g:draw_circle(8, 8, 6)
	end)
	local function position(v)
		assert(finite(v), "expected a finite knob value")
		dot.x = x + 128 * math.clamp((v - lo) / (hi - lo), 0, 1)
	end
	rawset(knob, "__position_indicator", position)
	position(knob.value)
	return knob
end
