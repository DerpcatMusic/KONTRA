-- UVIScript on the engine's host calls. `__host(action, ...)` is the only way
-- out; it exists only while a callback runs. `Action` maps names to ids.
-- Units at the host: time in microseconds, volume in millidecibels, tune in
-- millicents, pan in per mille.

-- UVIWorkstation's own prelude ("lua compat", 4.0.9 binary) gives a VM newer
-- than Lua 5.1 back the 5.1 names its scripts use.
string.gfind = string.gfind or string.gmatch

-- Ordered iteration over string-keyed container tables (e.g.
-- `Program.modulations`) whose metatable carries the underlying sequence in
-- `__list`, so both `pairs()` (string keys only) and `ipairs()` (1..#list)
-- match UVI Workstation / Falcon.
local raw_ipairs = ipairs
function ipairs(t)
	if type(t) == "table" then
		local mt = getmetatable(t)
		if type(mt) == "table" and mt.__list ~= nil then
			return raw_ipairs(mt.__list)
		end
	end
	return raw_ipairs(t)
end

-- Luau's matcher retries from every start, so a pattern like "(.-)/()" over a
-- long subject with no "/" left costs the subject's length squared in one
-- call nothing can interrupt. A literal the pattern requires that the rest of
-- the subject lacks means no match: one plain search says so first. Same
-- results, linear.
do
	local find, match, gmatch, sub = string.find, string.match, string.gmatch, string.sub
	local required_cache = {}
	-- The first character `p` requires (nil if none is certain).
	local function required(p)
		local cached = required_cache[p]
		if cached ~= nil then
			return cached or nil
		end
		local found = false
		local i, n = 1, #p
		if sub(p, 1, 1) == "^" then
			i = n + 1 -- anchored: leave it to the matcher
		end
		while i <= n do
			local c = sub(p, i, i)
			local literal, at = nil, i + 1
			if c == "%" then
				local d = sub(p, i + 1, i + 1)
				if d == "b" then
					at = i + 4
				elseif d == "f" then
					at = i + 2
					if sub(p, at, at) == "[" then
						at = (find(p, "]", at, true) or n) + 1
					end
				elseif d ~= "" and find(d, "^%p") then
					literal, at = d, i + 2
				else
					at = i + 2
				end
			elseif c == "[" then
				local close = i + 1
				if sub(p, close, close) == "^" then
					close = close + 1
				end
				if sub(p, close, close) == "]" then
					close = close + 1
				end
				while close <= n and sub(p, close, close) ~= "]" do
					close = close + (sub(p, close, close) == "%" and 2 or 1)
				end
				at = close + 1
			elseif c == "(" or c == ")" or c == "." or c == "$" then
				at = i + 1
			else
				literal = c
			end
			local q = sub(p, at, at)
			if literal and q ~= "*" and q ~= "-" and q ~= "?" then
				found = literal
				break
			end
			if c == "(" or c == ")" then
				-- zero width: a quantifier cannot follow
			elseif q == "*" or q == "-" or q == "?" or q == "+" then
				at = at + 1
			end
			i = at
		end
		required_cache[p] = found
		return found or nil
	end
	-- Whether a match can start at or after `init` (false: certainly none).
	local function possible(s, p, init)
		local lit = required(p)
		return not lit or find(s, lit, init, true) ~= nil
	end
	string.find = function(s, p, init, plain)
		if plain or type(s) ~= "string" or type(p) ~= "string" or possible(s, p, init) then
			return find(s, p, init, plain)
		end
		return nil
	end
	string.match = function(s, p, init)
		if type(s) ~= "string" or type(p) ~= "string" or possible(s, p, init) then
			return match(s, p, init)
		end
		return nil
	end
	local function gmatch_linear(s, p)
		if type(s) ~= "string" or type(p) ~= "string" or not required(p) then
			return gmatch(s, p)
		end
		local pos, last = 1, nil
		return function()
			while pos <= #s + 1 and possible(s, p, pos) do
				local r = table.pack(find(s, p, pos))
				if r[1] == nil then
					break
				end
				local first, stop = r[1], r[2]
				if stop + 1 == last then
					pos = first + 1 -- an empty match where the last ended: move on
				else
					pos, last = stop + 1, stop + 1
					if r.n == 2 then
						return sub(s, first, stop)
					end
					return table.unpack(r, 3, r.n)
				end
			end
			pos = #s + 2
			return nil
		end
	end
	string.gmatch = gmatch_linear
	string.gfind = gmatch_linear
end
table.getn = table.getn or function(t) return #t end
math.log10 = math.log10 or function(x) return math.log(x, 10) end
math.pow = math.pow or function(a, b) return a ^ b end
math.mod = math.mod or function(a, b) return a % b end
unpack = unpack or table.unpack
loadstring = loadstring or load

-- Calls made while the script loads, before any callback, wait for init.
local ACT = Action
local ACT_IGNORE_EVENT = ACT.IgnoreEvent
local ACT_STOP_WAIT = ACT.StopWait
local ACT_MIDI_CHANNEL = ACT.MidiChannel
local ACT_PLAY_NOTE = ACT.PlayNote
local ACT_NOTE_OFF = ACT.NoteOff
local ACT_IGNORE_CONTROLLER = ACT.IgnoreController
local _rt = {
	arrived = {},
	posted = {},
	fade_gen = {},
	voice_gain = {},
	voice_gain_count = 0,
	beat_acc = 0,
	beat_last_ms = nil,
	note_cb_epoch = 0,
	note_time_base_ms = nil,
	note_time_epoch = 0,
	note_time_seq = 0,
	woke_from_release = setmetatable({}, { __mode = "k" }),
	lfo_ext = { Invert = true, Bipolar = true },
	osc_impl = {
		BaseNote = true, CoarseTune = true, FineTune = true, Pitch = true,
		Gain = true, Reverse = true, SampleStart = true, LoopStart = true,
		LoopEnd = true, Bypass = true, StartOffset = true, SampleEnd = true,
		Mute = true, Pan = true,
	},
	kg_impl = {
		LowKey = true, HighKey = true, LowVelocity = true, HighVelocity = true,
		Tune = true, CoarseTune = true, FineTune = true, Gain = true,
		Pan = true, Mute = true, Bypass = true,
	},
}
local pending, pending_routes = {}, {}
local function host_call_id(act, ...)
	if not __host then
		table.insert(pending, table.pack(act, ...))
		return
	end
	return __host(act, ...)
end
local host_call = function(name, ...)
	local act = ACT[name]
	if not __host then
		table.insert(pending, table.pack(act, ...))
		return
	end
	return __host(act, ...)
end

-- UVI's event types are MIDI status bytes: scripts build events with
-- `type = 176` (VWinds' hornScript3 logs `type=224` for a bend).
Event = {
	NoteOn = 144,
	NoteOff = 128,
	ControlChange = 176,
	PitchBend = 224,
	AfterTouch = 208,
	PolyAfterTouch = 160,
	ProgramChange = 192,
	-- The spellings this prelude used first.
	MidiAftertouch = 208,
	PolyAftertouch = 160,
}
Event.Type = Event

-- The controller-type event a handler is hearing, and what it posted of
-- it: UVI keeps an event its handler does not post from the instrument,
-- and a posted one reaches it as posted (changed fields and all).
local hearing = nil
local arrived = nil
local posted = nil
local posted_delta = 0
-- Settles the heard event once: when its handler returns, or at the
-- handler's first wait, while the engine still waits on the callback. A
-- postEvent after that sends the event on its own.
local decide

-- Anything a script asks of an object this host does not model answers
-- nothing instead of failing the script.
local inert = {}
inert.__index = function()
	return function() end
end

-- A saved value's text as a value like `value`: a boolean, a number, else
-- the text.
local function parsed(text, value)
	local n = tonumber(text)
	if type(value) == "boolean" then
		return n ~= nil and n ~= 0
	end
	return n or text
end

-- A widget's saved value when the program has one, else `value`.
local function restored(name, value)
	local text = name and __saved[name]
	if text == nil then
		return value
	end
	return parsed(text, value)
end

local kinds = {
	"Knob", "Slider", "NumBox", "Menu", "OnOffButton", "Button", "MultiStateButton",
	"Label", "Image", "Panel", "Viewport", "Table", "WaveView", "AudioMeter", "XY",
	"TextEditor", "MultiSlider", "ModulationEditor", "Waveform", "SVG", "Path", "DnDArea",
	"StepModulation", "ParamKnob", "ParamSlider", "ParamOnOffButton", "ParamMenu", "ParamNumBox",
	"ParameterValue", "FileSelector",
}
-- Per-kind set-up the widgets chunk (widgets.lua) registers, and what
-- watches a program parameter (`ParameterValue`).
__ui_init = {}
local init = __ui_init
local pressed = { Button = true, OnOffButton = true, MultiStateButton = true }
local is_kind = {}
for _, kind in ipairs(kinds) do
	is_kind[kind] = true
end
local widget

-- A container makes children (`panel:Label{...}`); any other method is inert.
-- A capitalised key no widget has (`w.Widget`) is nil: scripts test for it.
-- A widget's value lives in `__value`: assigning `w.value` runs its
-- `changed`, as UVIWorkstation's setter does (VWinds' preset arrows set
-- `menu.value` and rely on it), except from inside its own `changed`.
-- Widget work may suspend inside changed. The machine clears a cancelled
-- thread's scope before reusing it; any widget still holding that scope can
-- then accept a new changed callback.
local route_scopes = setmetatable({}, {__mode = "k"})
local route_generation = 0
__route_scopes = route_scopes
local function enter_route_scope(co)
	local scope = route_scopes[co]
	if not scope then
		scope = {}
		route_scopes[co] = scope
	end
	if not scope[1] then
		-- A cancelled widget can still refer to this reused scope.
		route_generation += 1
		scope[2] = route_generation
	end
	scope[1] = (scope[1] or 0) + 1
	return scope
end
local function leave_route_scope(scope)
	scope[1] -= 1
	if scope[1] == 0 then
		scope[1] = nil
		scope[2] = nil
	end
end

-- The UI the script builds, for the editor: every widget in the order the
-- script made it (its index there names it), the page's size, picture and
-- colour, whether it asked for a performance view, and monotonic dirty
-- revisions (`__rev`, `__geom_rev`, `__page_rev`) so audio-thread readers skip
-- full scans when nothing visual changed.
__ui = {
	widgets = {},
	width = 720,
	height = 480,
	__rev = 0,
	__geom_rev = 0,
	__page_rev = 0,
	__next_z = 0,
	__min_z = 0,
}

local function mark_page_dirty()
	local rev = (__ui.__rev or 0) + 1
	__ui.__rev = rev
	__ui.__page_rev = (__ui.__page_rev or 0) + 1
end

local function mark_dirty(w, geom)
	local rev = (__ui.__rev or 0) + 1
	__ui.__rev = rev
	if w then
		rawset(w, "__rev", rev)
	end
	if geom then
		__ui.__geom_rev = (__ui.__geom_rev or 0) + 1
	end
end

__mark_dirty = mark_dirty
__mark_page_dirty = mark_page_dirty

-- Every write counts except one made by this control's routing coroutine,
-- including echoes in changed. A write by another coroutine still counts.
local function wrote(w, v)
	local was = rawget(w, "__value")
	if was ~= v then
		local position = rawget(w, "__position_indicator")
		if position then position(v) end
		rawset(w, "__value", v)
		mark_dirty(w, false)
	end
	local co = coroutine.running()
	local scope = co and route_scopes[co]
	if not (scope and scope[w]) then
		rawset(w, "__writes", (rawget(w, "__writes") or 0) + 1)
	end
end
local function run_changed(w, mods)
	local changed = rawget(w, "changed")
	local owner = rawget(w, "__changing")
	local generation = rawget(w, "__changing_generation")
	if type(changed) ~= "function" or owner == true or (owner and generation and generation == owner[2]) then
		return
	end
	local co = coroutine.running()
	local scope = co and route_scopes[co]
	if scope and scope[2] then
		rawset(w, "__changing_generation", scope[2])
		rawset(w, "__changing", scope)
	else
		rawset(w, "__changing", true)
	end
	local ok, err = pcall(changed, w, mods)
	rawset(w, "__changing", nil)
	if not ok then
		error(err, 0)
	end
end

-- A menu's items: read, renamed (VWinds marks a loaded preset `Name*`),
-- added and cleared. Each change moves the list's revision, which the
-- editor reads to copy the items again.
local function items_changed(w)
	rawset(w, "__items_revision", (rawget(w, "__items_revision") or 0) + 1)
	mark_dirty(w, true)
end
local menu_methods = {
	getText = function(w, i)
		return rawget(w, "items")[i or w.value] or ""
	end,
	setItem = function(w, i, text)
		rawget(w, "items")[i] = text
		items_changed(w)
	end,
	addItem = function(w, text)
		table.insert(rawget(w, "items"), text)
		items_changed(w)
		return #rawget(w, "items")
	end,
	clear = function(w)
		table.clear(rawget(w, "items"))
		items_changed(w)
	end,
}

-- A widget's place, size, and tracked visual properties: stored under internal
-- `__*` keys so constructor fields (`x`, `y`, `width`, `height`, `w`, `h`),
-- post-construction assignments (`w.width = 80`, `w.visible = false`), and
-- method setters (`w:setBounds(...)`) all update `width_set`/`height_set` and
-- bump the UI dirty revisions.
local geometry = { pos = true, position = true, size = true, bounds = true }
local tracked = {
	x = "__x",
	y = "__y",
	width = "__width",
	height = "__height",
	w = "__width",
	h = "__height",
	visible = "__visible",
	enabled = "__enabled",
	alpha = "__alpha",
	text = "__text",
	displayText = "__displayText",
	image = "__image",
	normalImage = "__normalImage",
	pressedImage = "__pressedImage",
	overImage = "__overImage",
	overPressedImage = "__overPressedImage",
	backgroundImage = "__backgroundImage",
	handleImage = "__handleImage",
	stripImage = "__stripImage",
	stripSteps = "__stripSteps",
	stripHorizontal = "__stripHorizontal",
	svg = "__svg",
	backgroundColour = "__backgroundColour",
	textColour = "__textColour",
	fillColour = "__fillColour",
	sliderColour = "__sliderColour",
	backgroundColourOn = "__backgroundColourOn",
	backgroundColourOff = "__backgroundColourOff",
	textColourOn = "__textColourOn",
	textColourOff = "__textColourOff",
	z = "__z",
	zOrder = "__z",
}
local geom_keys = {
	x = true,
	y = true,
	width = true,
	height = true,
	w = true,
	h = true,
	z = true,
	zOrder = true,
	normalImage = true,
	pressedImage = true,
	overImage = true,
	overPressedImage = true,
	backgroundImage = true,
	handleImage = true,
	stripImage = true,
	stripSteps = true,
	stripHorizontal = true,
	svg = true,
	backgroundColour = true,
	textColour = true,
	fillColour = true,
	sliderColour = true,
	backgroundColourOn = true,
	backgroundColourOff = true,
	textColourOn = true,
	textColourOff = true,
}

local function place(w, key, v)
	local n = function(i)
		return tonumber(v[i])
	end
	local at = key == "bounds" and 2 or 0
	if key ~= "size" then
		rawset(w, "__x", n(1) or rawget(w, "__x") or 0)
		rawset(w, "__y", n(2) or rawget(w, "__y") or 0)
	end
	if key == "size" or key == "bounds" then
		local nw, nh = n(at + 1), n(at + 2)
		if nw ~= nil then
			rawset(w, "__width", nw)
			rawset(w, "__width_set", true)
		end
		if nh ~= nil then
			rawset(w, "__height", nh)
			rawset(w, "__height_set", true)
		end
	end
	mark_dirty(w, true)
end

local widget_methods = {
	setBounds = function(self, x, y, width, height)
		if type(x) == "table" then
			place(self, "bounds", x)
		else
			place(self, "bounds", { x, y, width, height })
		end
	end,
	setPosition = function(self, x, y)
		if type(x) == "table" then
			place(self, "pos", x)
		else
			place(self, "pos", { x, y })
		end
	end,
	setPos = function(self, x, y)
		if type(x) == "table" then
			place(self, "pos", x)
		else
			place(self, "pos", { x, y })
		end
	end,
	setSize = function(self, width, height)
		if type(width) == "table" then
			place(self, "size", width)
		else
			place(self, "size", { width, height })
		end
	end,
	getBounds = function(self)
		return { rawget(self, "__x") or 0, rawget(self, "__y") or 0, rawget(self, "__width") or 0, rawget(self, "__height") or 0 }
	end,
	getPosition = function(self)
		return { rawget(self, "__x") or 0, rawget(self, "__y") or 0 }
	end,
	getSize = function(self)
		return { rawget(self, "__width") or 0, rawget(self, "__height") or 0 }
	end,
	setVisible = function(self, v)
		self.visible = v == true
	end,
	isVisible = function(self)
		return rawget(self, "__visible") ~= false
	end,
	setEnabled = function(self, v)
		self.enabled = v == true
	end,
	isEnabled = function(self)
		return rawget(self, "__enabled") ~= false
	end,
	setAlpha = function(self, a)
		self.alpha = tonumber(a) or self.alpha
	end,
	setText = function(self, s)
		self.text = s
	end,
	setImage = function(self, p)
		self.image = p
	end,
	setBackgroundImage = function(self, p)
		self.backgroundImage = p
	end,
	setNormalImage = function(self, p)
		self.normalImage = p
	end,
	setPressedImage = function(self, p)
		self.pressedImage = p
	end,
	setOverImage = function(self, p)
		self.overImage = p
	end,
	setOverPressedImage = function(self, p)
		self.overPressedImage = p
	end,
	setHandleImage = function(self, p)
		self.handleImage = p
	end,
	setStripImage = function(self, image, steps, horizontal)
		rawset(self, "__stripImage", image)
		rawset(self, "__stripSteps", steps)
		if horizontal ~= nil then
			rawset(self, "__stripHorizontal", horizontal == true)
		end
		mark_dirty(self, true)
	end,
	setZOrder = function(self, z)
		self.z = tonumber(z) or 0
	end,
	toFront = function(self)
		__ui.__next_z = (__ui.__next_z or 0) + 1
		self.z = __ui.__next_z
	end,
	toBack = function(self)
		__ui.__min_z = (__ui.__min_z or 0) - 1
		self.z = __ui.__min_z
	end,
}

local widget_meta = {
	__newindex = function(w, key, v)
		if key == "length" and rawget(w, "__resize") then
			w:__resize(v)
		elseif key == "size" and type(v) == "number" and rawget(w, "__resize") then
			w:__resize(v)
		elseif geometry[key] and type(v) == "table" then
			place(w, key, v)
		elseif key == "width" or key == "w" then
			rawset(w, "__width", tonumber(v) or 0)
			rawset(w, "__width_set", true)
			mark_dirty(w, true)
		elseif key == "height" or key == "h" then
			rawset(w, "__height", tonumber(v) or 0)
			rawset(w, "__height_set", true)
			mark_dirty(w, true)
		elseif key == "x" or key == "y" then
			rawset(w, tracked[key], tonumber(v) or 0)
			mark_dirty(w, true)
		elseif key == "selected" then
			w.value = v
		elseif key == "value" and rawget(w, "__target") then
			-- A bound widget mirrors its parameter; only a `ParameterValue` writes it.
			if rawget(w, "kind") == "ParameterValue" then
				local target = rawget(w, "__target")
				if __write_target then
					__write_target(w, target, v, nil)
				else
					target[1]:setParameter(target[2], v)
				end
			end
		elseif key == "value" then
			wrote(w, v)
			run_changed(w)
		elseif tracked[key] then
			local slot = tracked[key]
			local was = rawget(w, slot)
			rawset(w, slot, v)
			if was ~= v then
				mark_dirty(w, geom_keys[key] == true)
			end
		else
			local was = rawget(w, key)
			rawset(w, key, v)
			if was ~= v and type(key) == "string" and string.sub(key, 1, 2) ~= "__" and key ~= "changed" then
				mark_dirty(w, true)
			end
		end
	end,
	__index = function(w, key)
		if key == "value" or key == "selected" then
			local target = rawget(w, "__target")
			if target then
				local raw = target[1]:getParameter(target[2])
				if rawget(w, "kind") == "ParamMenu" and type(raw) == "boolean" then
					return raw and 2 or 1
				end
				return raw
			end
			return rawget(w, "__value")
		elseif key == "displayName" or key == "tooltip" then
			return rawget(w, "name")
		elseif key == "length" and rawget(w, "items") then
			return #rawget(w, "items")
		elseif key == "length" and rawget(w, "__resize") then
			return #rawget(w, "values")
		elseif key == "length" then
			-- Only lists have one: Augmented Orchestra tells menus from
			-- knobs by `w.length ~= nil` and hides the menus.
			return nil
		elseif key == "bound" then
			return rawget(w, "__target") ~= nil
		elseif key == "pos" or key == "position" then
			return { rawget(w, "__x") or 0, rawget(w, "__y") or 0 }
		elseif key == "size" then
			return { rawget(w, "__width") or 0, rawget(w, "__height") or 0 }
		elseif key == "bounds" then
			return { rawget(w, "__x") or 0, rawget(w, "__y") or 0, rawget(w, "__width") or 0, rawget(w, "__height") or 0 }
		end
		local items = rawget(w, "items")
		if items and (key == "text" or key == "selectedText") then
			return items[rawget(w, "__value")] or ""
		end
		if tracked[key] then
			return rawget(w, tracked[key])
		end
		if items and menu_methods[key] then
			return menu_methods[key]
		end
		if widget_methods[key] then
			return widget_methods[key]
		end
		if is_kind[key] then
			return function(parent, ...)
				local child = widget(key, ...)
				child.__parent = parent
				return child
			end
		end
		if string.match(key, "^%u") then
			return nil
		end
		return function() end
	end,
}

-- A saved table's cells: values separated by spaces, with decimal commas.
local function cells(text)
	local values = {}
	if type(text) == "string" then
		for item in string.gmatch(text, "%S+") do
			table.insert(values, tonumber((string.gsub(item, ",", "."))) or 0)
		end
	end
	return values
end

-- A Table widget: `size` values, each indexed from 1.
local function table_widget(w, name, fields)
	local size = tonumber(fields[2]) or 0
	local values = cells(name and __saved[name])
	for i = #values + 1, size do
		values[i] = tonumber(fields[3]) or 0
	end
	w.values = values
	rawset(w, "__table_size", size)
	w.min, w.max, w.integer = tonumber(fields[4]) or 0, tonumber(fields[5]) or 1, fields[6] == true
	-- UVIWorkstation 4.0.9: an index outside 1..size reads the widget's own
	-- value, its default clamped to min..max, and
	-- a write there is dropped.
	local lo, hi = w.min, w.max
	local own = math.min(math.max(tonumber(fields[3]) or 0, math.min(lo, hi)), math.max(lo, hi))
	local function at(index)
		local i = tonumber(index)
		i = i and (i < 0 and math.ceil(i) or math.floor(i))
		return i and i >= 1 and i <= #values and i or nil
	end
	-- `length = n` resizes it; entries added take the widget's default.
	w.__resize = function(self, n)
		n = math.max(0, math.floor(tonumber(n) or #values))
		for i = #values + 1, n do
			values[i] = tonumber(rawget(self, "default")) or tonumber(fields[3]) or 0
		end
		for i = #values, n + 1, -1 do
			values[i] = nil
		end
		rawset(self, "__table_size", #values)
		mark_dirty(self, true)
	end
	-- ponytail: Table:setRange moves the range the out-of-range read clamps
	-- to; the stored values are not clamped (the AO step table's checkbox
	-- switches between 0..1 and -1..1; unmeasured whether UVI clamps).
	w.setRange = function(self, min, max)
		lo, hi = tonumber(min) or lo, tonumber(max) or hi
		self.min, self.max = lo, hi
		own = math.min(math.max(own, math.min(lo, hi)), math.max(lo, hi))
		mark_dirty(self, true)
	end
	w.setValue = function(self, index, v, call)
		local i = at(index)
		if i then
			local was = values[i]
			values[i] = v
			if was ~= v then
				mark_dirty(self, false)
			end
			-- `changed(self, index)`, unless the script asked it not to.
			if call ~= false then
				run_changed(self, i)
			end
		end
	end
	w.getValue = function(self, index)
		local i = at(index)
		return i and self.values[i] or own
	end
	return w
end

-- Widgets with a saved value, in the order the script made them.
local saved_widgets = {}

-- What a user or host can move, by name: each live macro as the program
-- tree makes it, then each named widget as the script does.
__controls = {}
-- `setValue`'s second argument for a move that runs `changed` even when the
-- value stays (a user's edit).
__FORCE = {}
local function force(w)
	return w.kind ~= "Table" and __FORCE or nil
end

-- Control `id` (0-based in `__controls`) moves to `value` and runs its
-- `changed`, as a user's edit would; a button reads nonzero as on.
function __control(id, value)
	local c = __controls[id + 1]
	if c and type(c.value) == "boolean" then
		c:setValue(value ~= 0, __FORCE)
	elseif c then
		c:setValue(value, force(c))
	end
end
-- Control `id` moves to its own value's place in its range times
-- `1 + scale`, plus `m`, held within it (a format's connection onto a knob);
-- its `changed` runs when the value moves. Its own value is what a restore,
-- the player or the script last set: the routes move from it, not from
-- where they last left it, so a preset's value (Augmented Orchestra's
-- `MIDICurve_1=-0.99999899`) holds until a route moves.
function __control_mod(id, scale, m)
	local c = __controls[id + 1]
	local lo, hi = tonumber(c and c.min), tonumber(c and c.max)
	local own = tonumber(c and c.value)
	if not (lo and hi and own) or hi == lo then
		return
	end
	-- Any write since the route's own (a script's, the player's, a
	-- restore's, even of the routed value) is the new base.
	local writes = rawget(c, "__writes") or 0
	local base = rawget(c, "__route_base")
	if base == nil or writes ~= rawget(c, "__routed_at") then
		base = own
	end
	local u = math.min(math.max((base - lo) / (hi - lo) * (1 + scale) + m, 0), 1)
	-- Routes at rest leave it exactly where it was.
	local v = (scale == 0 and m == 0) and base or lo + u * (hi - lo)
	-- Its own flag: an unset one reads through the widget's methods.
	if rawget(c, "integer") == true then
		v = math.floor(v + 0.5)
	end
	-- Kept before the write: a `changed` that fails or waits leaves it.
	rawset(c, "__route_base", base)
	rawset(c, "__routed_at", writes)
	local co = coroutine.running()
	local scope = co and enter_route_scope(co)
	if scope then
		scope[c] = (scope[c] or 0) + 1
	end
	local ok, err = pcall(c.setValue, c, v)
	if scope then
		local n = scope[c] - 1
		scope[c] = n > 0 and n or nil
		leave_route_scope(scope)
	end
	if not ok then
		error(err, 0)
	end
end
-- After the script's body: each persistent widget takes its saved value and,
-- when that moves it from what the body left, runs its `changed`, before
-- `onLoad` (lua.uvi.net, Widget::persistent: "Persistent widgets will call
-- their changed function on reload"; onLoad: "after restoring widgets
-- values"). A value the body already set does not run it again, as JUCE's
-- controls under UVI notify only a change: Augmented Orchestra's twenty LFO
-- shape buttons each select themselves in `changed`, so running every one
-- left the last selected (shape 20 over the saved 1, and its LFO preset over
-- the program's), where every factory preset UVI saved keeps the first.
__restore_errors = {}
local building_ui = true
function __restore()
	building_ui = false
	if __ui_built then
		__ui_built()
	end
	local list = saved_widgets
	saved_widgets = {}
	for _, w in ipairs(list) do
		-- Each `changed` runs on its own: one that fails (VWinds' `dynamics`
		-- names a Macro 7 its Bb Clarinet lacks) leaves the rest restored.
		if w.persistent ~= false then
			rawset(w, "__restored", true)
			local ok, err = pcall(w.setValue, w, restored(w.name, w.value))
			if not ok then
				table.insert(__restore_errors, tostring(w.name) .. ": " .. tostring(err))
			end
		end
	end
end

-- A widget, from `Kind(name, value, ...)` or `Kind{name, value, field=...}`.
widget = function(kind, name, value, ...)
	local fields = { name, value, ... }
	-- A bound widget is made from an element and a parameter name, not a field table.
	if type(name) == "table" and getmetatable(name) == nil then
		fields = name
		name, value = fields[1], fields.value or fields[2]
	end
	if type(name) == "table" or type(name) == "userdata" then
		name = nil
	end
	local rest = { fields[3] }
	local items
	if kind == "Menu" or kind == "MultiStateButton" then
		-- Menu(name, items, selected): the value is the item's index.
		items = type(value) == "table" and value or {}
		value = tonumber(rest[1]) or 1
	end
	if type(value) ~= "number" and type(value) ~= "boolean" then
		value = kind ~= "OnOffButton" and kind ~= "Button" and 0
	end
	-- Reserve the restore flag and tracked geometry/visual backing slots at creation.
	local w = setmetatable({
		kind = kind,
		name = name,
		interceptsMouseClicks = true,
		persistent = true,
		__alpha = 1,
		__enabled = true,
		__visible = true,
		__x = 0,
		__y = 0,
		__width = 0,
		__height = 0,
		__width_set = false,
		__height_set = false,
		__z = 0,
		__rev = 0,
		__restored = false,
	}, widget_meta)
	for k, v in pairs(fields) do
		if type(k) == "string" and k ~= "value" and not geometry[k] then
			if k == "width" or k == "w" then
				rawset(w, "__width", tonumber(v) or 0)
				rawset(w, "__width_set", true)
			elseif k == "height" or k == "h" then
				rawset(w, "__height", tonumber(v) or 0)
				rawset(w, "__height_set", true)
			elseif k == "x" or k == "y" then
				rawset(w, tracked[k], tonumber(v) or 0)
			elseif tracked[k] then
				rawset(w, tracked[k], v)
			else
				rawset(w, k, v)
			end
		end
	end
	-- Made with its value: no `changed` runs yet.
	rawset(w, "__value", value)
	w.items = items
	if kind == "Slider" and rawget(w, "vertical") == nil then
		rawset(w, "vertical", fields[6] == true)
	end
	if kind == "Knob" or kind == "Slider" or kind == "NumBox" then
		-- `Knob(name, value, min, max, integer)`: the range by place too.
		for at, key in ipairs({ "min", "max", "integer" }) do
			if rawget(w, key) == nil then
				w[key] = fields[at + 2]
			end
		end
	end
	if kind == "Image" and rawget(w, "__image") == nil and type(name) == "string" then
		-- `Image{path, ...}`: its first field is its picture.
		rawset(w, "__image", name)
	end
	if kind == "SVG" and rawget(w, "__svg") == nil and type(name) == "string" then
		rawset(w, "__svg", name)
	end
	table.insert(__ui.widgets, w)
	mark_page_dirty()
	if init[kind] then
		init[kind](w, fields)
	end
	if name ~= nil and __saved[name] ~= nil and kind ~= "Table" then
		table.insert(saved_widgets, w)
	end
	-- UVI names it `position` (UVIWorkstation's Widget properties: width,
	-- height, position, bounds); `pos` is kept for scripts that use it.
	-- Apply table geometry after scalar fields without clobbering `x`/`y`/`width`/`height`.
	if type(fields.bounds) == "table" then
		place(w, "bounds", fields.bounds)
	end
	local pos = type(fields.position) == "table" and fields.position or (type(fields.pos) == "table" and fields.pos or nil)
	if pos then
		place(w, "pos", pos)
	end
	if type(fields.size) == "table" then
		place(w, "size", fields.size)
	end
	if kind == "Table" or kind == "StepModulation" then
		if kind == "StepModulation" and tonumber(fields[2]) == nil then
			fields[2] = tonumber(fields.numSteps) or tonumber(fields.steps) or 16
		end
		return table_widget(w, name, fields)
	end
	if kind == "XY" then
		if name ~= nil then
			table.insert(__controls, w)
		end
		return w
	end
	-- A script's setValue runs `changed` only when the value changes, as
	-- JUCE's controls under UVI do: W Strings Harmonic's linked arpeggiator
	-- buttons set each other and recursed without end. A user's move always
	-- runs it (`__FORCE`); a restore, when it moves the widget. A `changed`
	-- that failed leaves the value unsettled, so setting it again (the same
	-- preset reloaded) runs `changed` again.
	w.setValue = function(self, v, run)
		local target = rawget(self, "__target")
		if target then
			if rawget(self, "kind") == "ParameterValue" then
				if __write_target then
					__write_target(self, target, v, run)
				else
					target[1]:setParameter(target[2], v)
				end
				return
			end
			local pv = v
			if type(target[1]:getParameter(target[2])) == "boolean" then
				if rawget(self, "kind") == "ParamMenu" and type(v) == "number" then
					pv = (v >= 2)
				else
					pv = (v == true or (type(v) == "number" and v ~= 0))
				end
			end
			if __write_target then
				__write_target(self, target, pv, run)
			else
				target[1]:setParameter(target[2], pv)
			end
			return
		end
		local was = rawget(self, "__value")
		wrote(self, v)
		if run ~= false and (run == __FORCE or v ~= was or rawget(self, "__unsettled")) then
			-- A click's modifier keys reach a button's `changed`; a script's
			-- own move has none.
			local click = run == __FORCE and pressed[kind]
			local mods = nil
			if click then
				local m = __widget_mods
				mods = {
					altDown = (m and m.altDown) == true,
					commandDown = (m and m.commandDown) == true,
					shiftDown = (m and m.shiftDown) == true,
				}
			end
			local ok, err = pcall(run_changed, self, mods)
			rawset(self, "__unsettled", not ok or nil)
			if not ok then
				error(err, 0)
			end
		end
	end
	w.getValue = function(self)
		return self.value
	end
	if name ~= nil then
		table.insert(__controls, w)
	end
	return w
end

for _, kind in ipairs(kinds) do
	_G[kind] = function(...)
		return widget(kind, ...)
	end
end
makePerformanceView = function()
	__ui.performance = true
	mark_page_dirty()
end
setSize = function(width, height)
	__ui.width, __ui.height = tonumber(width) or __ui.width, tonumber(height) or __ui.height
	mark_page_dirty()
end
setBackground = function(path)
	__ui.background = path
	mark_page_dirty()
end
setBackgroundColour = function(colour)
	__ui.colour = colour
	mark_page_dirty()
end
-- UVIScript's enumerations, in the order its reference lists them
-- (https://lua.uvi.net/class_mapper.html, class_unit.html); RectanglePlacement
-- takes JUCE's flags, which UVI wraps. The rest only need distinct values.
local function enum(names)
	local next_value = 0
	local t = setmetatable({}, {
		__index = function(t, key)
			next_value = next_value + 1
			rawset(t, key, next_value)
			return next_value
		end,
	})
	for i, name in ipairs(names or {}) do
		rawset(t, name, i - 1)
	end
	return t
end
Mapper = enum({ "Linear", "Exponential", "QuinticRoot", "QuarticRoot", "CubeRoot", "SquareRoot", "Quadratic", "Cubic", "Quartic", "Quintic" })
Mapper.Type = Mapper
Unit = enum({ "Generic", "Percent", "PercentNormalized", "Seconds", "MilliSeconds", "Hertz", "Decibels", "LinearGain", "UviFilter", "Pan", "Megabyte", "SemiTones", "Cents", "MidiKey" })
Unit.Type = Unit
FileFormat = enum({ "All", "Audio", "MIDI" })
FileFormat.Type = FileFormat
RectanglePlacement = {
	Left = 1, Right = 2, HorizontallyCentred = 4, Top = 8, Bottom = 16, VerticallyCentred = 32,
	StretchToFit = 64, FillDestination = 128, OnlyReduceInSize = 256, OnlyIncreaseInSize = 512,
	DoNotResize = 768, Centred = 36,
}
RectanglePlacement.Type = RectanglePlacement
for _, name in ipairs({ "DisplayType", "Justification", "MouseEvent", "Direction" }) do
	_G[name] = enum()
end
__API_VERSION__ = 23
__VERSION__ = "3.1.1"
__PLAYER__ = "Falcon"

-- The program tree from the format's `__program` module: parameters by
-- name; a layer's or keygroup's gain, pan, mute and bypass set the levels of
-- the engine groups its keygroups made.
-- The engine's event ids (kontra_vm::action::event).
local ALL_GROUPS = -1
local ALL_EVENTS = -1
local EVENT_SOURCE = 8
local ALLOW_GROUP = 10
local MOD_VALUE = 30
local ZONE_SLOT = 15
local START_OFFSET = 4096
local found, tree = pcall(require, "__program")
if not found or type(tree) ~= "table" then
	tree = { params = {}, db = 0, pan = 0, layers = {} }
end
do
	local ok, s = pcall(require, "__scope")
	if ok and type(s) == "table" and __scope == nil then
		__scope = s
	end
end
function _rt.scoped_layer()
	if type(__scope) == "table" then
		local sl = __scope.layer
		if sl ~= nil and sl ~= -1 and sl ~= 0 then
			return sl
		end
	end
	return nil
end

local flags = { Bypass = true, Mute = true, Solo = true, MidiMute = true, Streaming = true, Bipolar = true }

local containers = { "layers", "keygroups", "inserts", "auxs", "oscillators", "modulations", "eventProcessors", "busRouters" }

-- A connection the engine carries, from the format's `{Source, Destination,
-- Ratio, route key, amount per unit of Ratio, Bypass}`: setting its Ratio or
-- Bypass sets its route's amount (none while bypassed). One metatable for
-- all keeps a big program's thousands light.
local fields_at = { Source = 1, Destination = 2, Ratio = 3, Bypass = 6 }
local connection_definitions = {
	{ name = "Ratio", id = "Ratio", default = 0, min = -1, max = 1 },
	{ name = "Source", id = "Source", default = 0, min = 0, max = 1 },
	{ name = "Destination", id = "Destination", default = 0, min = 0, max = 1 },
	{ name = "Bypass", id = "Bypass", default = 0, min = 0, max = 1 },
}
local ROUTE_AMOUNT = Action.RouteAmount
local Connection = { parameterDefinitions = connection_definitions }
Connection.__index = Connection
function Connection.getParameter(c, name)
	local at = fields_at[name]
	return at and c[at]
end
function Connection.hasParameter(c, name)
	return fields_at[name] ~= nil
end
function Connection.setParameter(c, name, value)
	if name == "Ratio" and type(value) == "number" then
		c[3] = value
	elseif name == "Bypass" then
		c[6] = value == true or (type(value) == "number" and value ~= 0)
	else
		return
	end
	if c[4] >= 0 then
		local amount = c[6] and 0 or math.floor(c[3] * c[5] * 1e6 + 0.5)
		if __host then
			-- Straight to the host: a program's walk sets thousands at once.
			__host(ROUTE_AMOUNT, c[4], amount)
		else
			-- Before init only a route's last amount is kept: AO's knobs set
			-- the same routes hundreds of times while they load.
			pending_routes[c[4]] = amount
		end
	end
end

-- An element of the program tree, from the format's node: its parameters
-- and its children by container; modulations also by name.
-- ponytail: a definition's range is 0..max(1, value); the XML carries no
-- ranges, and only editor widgets read them.
local default_param_for_fields
local function definitions(e)
	local list, seen = {}, {}
	for name, value in pairs(e.params) do
		seen[name] = true
		local n = type(value) == "number" and value or (value == true and 1 or 0)
		table.insert(list, { name = name, id = name, default = n, min = 0, max = math.max(1, n) })
	end
	if default_param_for_fields then
		for _, name in ipairs(default_param_for_fields(e, nil, true)) do
			if not seen[name] then
				seen[name] = true
				local dv = default_param_for_fields(e, name, false)
				local n = type(dv) == "number" and dv or (dv == true and 1 or 0)
				table.insert(list, { name = name, id = name, default = n, min = 0, max = math.max(1, n) })
			end
		end
	end
	return list
end

-- Falcon elements are userdata: scripts tell one element from a list of
-- elements by type(). Each proxy's metatable holds only the shared `__index`
-- and its own fields as `__newindex`; methods are shared, containers made on
-- first use, so a big program's ten thousand elements stay light.
local EMPTY = {}
local LINKS, CONNECTIONS = {}, {}
local is_container = {}
for _, key in ipairs(containers) do
	is_container[key] = true
end
local function noop() end
local function fields_of(e)
	return getmetatable(e).__newindex
end

-- A script can redirect a keygroup after load. Only its original binding
-- represents the imported stack of sibling oscillators.
function _rt.last_group(fields)
	return fields.group == fields.group_first and fields.group_last or fields.group
end

-- A layer's play law, `line` its `{voice group, glide scope, own note
-- limit}`. `PlayMode` (Falcon manual, Layer editor; program.rs
-- `layer_polyphony`): 0 Poly, 1 Poly Portamento (each note slides from the
-- last), 2 Mono Retrigger, 3 Mono Portamento (a legato note takes over and
-- slides), 4 Mono Portamento Slide (a detached note slides too). The glide's
-- numbers: `PortamentoTime` seconds, `PortamentoMode` 1 per semitone,
-- `PortamentoCurve` -1..1.
local GLIDE_KNOBS = { PortamentoTime = 1, PortamentoMode = 2, PortamentoCurve = 3 }
local function set_line(line, name, value)
	local x = tonumber(value)
	if not x then
		return false
	end
	if name == "PlayMode" then
		local m = math.floor(x)
		local mono = m >= 2 and m <= 4
		local bit = function(b)
			return b and 1 or 0
		end
		host_call("VoiceLine", line[1], line[2], mono and 1 or line[3], bit(m == 3 or m == 4), bit(mono),
			bit(m == 1 or m == 3 or m == 4), bit(m == 3), bit(m ~= 1))
		return true
	elseif name == "Polyphony" then
		local limit = math.max(1, math.floor(x))
		line[3] = limit
		host_call("VoiceLine", line[1], line[2], limit, 0, 0, 0, 0, 1)
		return true
	elseif GLIDE_KNOBS[name] then
		host_call("GlideKnob", line[2], GLIDE_KNOBS[name], math.floor(x * 1e6 + 0.5))
		return true
	end
	return false
end

-- An AHD's or DAHDSR's times (seconds, 0..30), levels and curves, as
-- kontra-format-uvi's modulation.rs translates them; `env` is `{tag,
-- {group, envelope}, ...}`, envelope -1 a group's amplitude envelope.
-- A segment curve c passes (1 - c)/2 of its way at half its time: shape
-- 2 ln((1 + c)/(1 - c)), c within +-0.9998 (UVIWorkstation [ref]).
local ENVELOPE_PARAMS = {
	DelayTime = true, Delay = true,
	AttackTime = true, Attack = true,
	HoldTime = true, Hold = true,
	DecayTime = true, Decay = true,
	SustainLevel = true, Sustain = true,
	ReleaseTime = true, Release = true,
	AttackCurve = true, DecayCurve = true, ReleaseCurve = true,
	Bypass = true, LoopStart = true, LoopEnd = true, LoopMode = true, Speed = true,
	SmoothTime = true, Smooth = true, Range = true,
	VelocityAmount = true, VelocitySens = true, TriggerMode = true,
	Retrigger = true, NoteOffRetrigger = true, AttackDecayMode = true,
	DynamicRange = true, InvertVelocity = true,
	KeyToAttack = true, KeyToDecay = true,
	ManualTrigger = true, Punch = true,
	VelToAttack = true, VelToDecay = true,
	Bipolar = true, NumSteps = true, SyncToHost = true, Depth = true,
}
local ENV_ENGINE_PARAMS = {
	DelayTime = true, Delay = true,
	AttackTime = true, Attack = true,
	HoldTime = true, Hold = true,
	DecayTime = true, Decay = true,
	SustainLevel = true, Sustain = true,
	ReleaseTime = true, Release = true,
	AttackCurve = true, DecayCurve = true, ReleaseCurve = true,
}
local ENV_ALIAS_GROUPS = {
	{ "DelayTime", "Delay" },
	{ "AttackTime", "Attack" },
	{ "HoldTime", "Hold" },
	{ "DecayTime", "Decay" },
	{ "SustainLevel", "Sustain" },
	{ "ReleaseTime", "Release" },
	{ "VelocityAmount", "VelocitySens" },
	{ "SmoothTime", "Smooth" },
}
local ENV_PARAM_ALIASES = {}
for _, grp in ipairs(ENV_ALIAS_GROUPS) do
	for _, k in ipairs(grp) do
		ENV_PARAM_ALIASES[k] = grp
	end
end

local function micro(x)
	return math.floor(x * 1e6 + 0.5)
end
local function env_seconds(p, name, default, alt)
	local raw = p[name]
	if raw == nil and alt ~= nil then
		raw = p[alt]
	end
	return math.max(0, math.min(30, tonumber(raw) or default))
end
local function env_curve(p, name)
	local c = math.max(-0.9998, math.min(0.9998, tonumber(p[name]) or 0))
	return 2 * math.log((1 + c) / (1 - c))
end
local function set_envelope(p, env)
	local raw_sustain = p.SustainLevel
	if raw_sustain == nil then
		raw_sustain = p.Sustain
	end
	local sustain = math.max(0, math.min(1, tonumber(raw_sustain) or 1))
	local tag = env[1]
	local is_ahd = tag == "AHD" or tag == "AttackDecayEnv"
	local delay_s = is_ahd and 0 or env_seconds(p, "DelayTime", 0, "Delay")
	local attack_s = env_seconds(p, "AttackTime", 0, "Attack")
	local hold_default = tag == "AHD" and 1 or 0
	local hold_s = env_seconds(p, "HoldTime", hold_default, "Hold")
	local decay_default = is_ahd and 0.1 or 0
	local decay_s = env_seconds(p, "DecayTime", decay_default, "Decay")
	local release_s = is_ahd and 0 or env_seconds(p, "ReleaseTime", 0, "Release")
	local ac = micro(env_curve(p, "AttackCurve"))
	local dc = micro(env_curve(p, "DecayCurve"))
	local rc = is_ahd and 0 or micro(env_curve(p, "ReleaseCurve"))
	local delay = micro(delay_s)
	local attack = micro(attack_s)
	local hold = micro(hold_s)
	local decay = micro(decay_s)
	local sust = micro(sustain)
	local release = micro(release_s)
	local decays = sustain < 1 and decay_s > 0
	local fall = (decays and release_s == 0) and dc or rc
	if env._dl == delay and env._at == attack and env._hd == hold and env._dc == decay
		and env._su == sust and env._rl == release and env._ac == ac and env._dcc == dc
		and env._rc == rc and env._fl == fall then
		return
	end
	env._dl, env._at, env._hd, env._dc, env._su, env._rl, env._ac, env._dcc, env._rc, env._fl =
		delay, attack, hold, decay, sust, release, ac, dc, rc, fall
	if __host and __env_set_batch and env._tid then
		__env_set_batch(env._tid, is_ahd, delay, attack, hold, decay, sust, release, ac, dc, rc, fall)
		return
	end
	for i = 2, #env do
		local group, index = env[i][1], env[i][2]
		if index < 0 then
			host_call("AmpEnvelope", group, attack, hold, decay, sust, release, ac, fall, delay)
		elseif is_ahd then
			host_call("EnvelopePoint", group, index, 0, attack, 1000000, ac)
			host_call("EnvelopePoint", group, index, 1, hold, 1000000, 0)
			host_call("EnvelopePoint", group, index, 2, decay, 0, dc)
		else
			host_call("EnvelopePoint", group, index, 0, delay, 0, 0)
			host_call("EnvelopePoint", group, index, 1, attack, 1000000, ac)
			host_call("EnvelopePoint", group, index, 2, hold, 1000000, 0)
			host_call("EnvelopePoint", group, index, 3, decay, sust, dc)
			host_call("EnvelopePoint", group, index, 4, release, 0, rc)
		end
	end
end

-- An LFO's, MultiLFO's or StepEnvelope's wave, rate and clock as
-- kontra-format-uvi's modulation.rs translates them; `lfo` is `{tag,
-- {group, index}, ..., fixed}`, `fixed` for a user-table LFO, whose wave
-- is its table. WaveFormType (registry [ref]): its engine wave and
-- that wave's numbers as f32 bits (the chaos constants set at
-- [ref]); 5 AnalogSquare and 9 User keep the wave they have.
local LFO_PARAMS = {
	Freq = true,
	Rate = true,
	Frequency = true,
	Speed = true,
	SyncToHost = true,
	WaveFormType = true,
	Waveform = true,
	WaveForm = true,
	Retrigger = true,
	Invert = true,
	Bipolar = true,
	NumSteps = true,
	ManualTrigger = true,
	Phase = true,
	Smooth = true,
	Bypass = true,
	DelayTime = true,
	FadeTime = true,
	Delay = true,
	RiseTime = true,
	Depth = true,
	PulseWidth = true,
	NoiseDepth = true,
	NormalizeOutput = true,
	SawDepth = true,
	SineDepth = true,
	SquareDepth = true,
	TriangleDepth = true,
	Shape = true,
	Swing = true,
	Symmetry = true,
	InterpolationMode = true,
}
local LFO_ALIAS_GROUPS = {
	{ "Freq", "Rate", "Frequency", "Speed" },
	{ "WaveFormType", "Waveform", "WaveForm" },
	{ "DelayTime", "FadeTime", "Delay" },
}
local LFO_PARAM_ALIASES = {}
for _, grp in ipairs(LFO_ALIAS_GROUPS) do
	for _, k in ipairs(grp) do
		LFO_PARAM_ALIASES[k] = grp
	end
end

local function is_lfo_param(name)
	return LFO_PARAMS[name] == true or (type(name) == "string" and string.match(name, "^Level%d+$") ~= nil)
end
local CHAOS_TEN = 1092616192
local LFO_WAVES = {
	[0] = { 0 },
	[1] = { 4, 1056964608 },
	[2] = { 1 },
	[3] = { 3 },
	[4] = { 2 },
	[6] = { 5 },
	[7] = { 6, CHAOS_TEN, 1105199104, 1076535230, 1065353216, 1028730567 },
	[8] = { 7, 1041865114, 1045220557, CHAOS_TEN, 1077558641, 1030475397 },
}
local LFO_ENGINE_PARAMS = {
	Freq = true,
	Rate = true,
	Frequency = true,
	Speed = true,
	SyncToHost = true,
	WaveFormType = true,
	Waveform = true,
	WaveForm = true,
	Retrigger = true,
	NumSteps = true,
	ManualTrigger = true,
}
local WAVE_NONE = { -1 }
local function set_lfo(p, lfo)
	local tag = lfo[1]
	local wave = WAVE_NONE
	if tag == "LFO" and not lfo.fixed then
		local raw_wave = p.WaveFormType
		if raw_wave == nil then
			raw_wave = p.Waveform ~= nil and p.Waveform or p.WaveForm
		end
		wave = LFO_WAVES[math.floor(tonumber(raw_wave) or 0)] or WAVE_NONE
	end
	local sync = p.SyncToHost == true or (tonumber(p.SyncToHost) or 0) ~= 0
	local steps = tag == "StepEnvelope"
	local freq = tonumber(p.Freq or p.Rate or p.Frequency or p.Speed) or (steps and 0.25 or 0.5)
	-- A random wave draws twice a cycle; a step envelope's cycle is its steps.
	local per = steps and (tonumber(p.NumSteps) or 16) or (wave[1] == 5 and 2 or 1)
	local kind, speed = -1, 0
	if freq > 0 then
		kind = sync and 1 or 0
		speed = sync and freq * per or freq / per
	end
	local retrigger = tonumber(p.Retrigger) or (steps and 0 or 1)
	if p.ManualTrigger == true or (tonumber(p.ManualTrigger) or 0) ~= 0 then
		retrigger = 1
	end
	local clock = (retrigger == 0 or retrigger == 1) and retrigger or -1
	local speed_int = math.floor(speed * 1e6 + 0.5)
	local w1, w2, w3, w4, w5, w6 = wave[1], wave[2] or 0, wave[3] or 0, wave[4] or 0, wave[5] or 0, wave[6] or 0
	if lfo._w1 == w1 and lfo._w2 == w2 and lfo._w3 == w3 and lfo._w4 == w4
		and lfo._w5 == w5 and lfo._w6 == w6 and lfo._k == kind
		and lfo._s == speed_int and lfo._c == clock then
		return
	end
	lfo._w1, lfo._w2, lfo._w3, lfo._w4, lfo._w5, lfo._w6, lfo._k, lfo._s, lfo._c =
		w1, w2, w3, w4, w5, w6, kind, speed_int, clock
	if __host and __lfo_set_batch and lfo._tid then
		__lfo_set_batch(lfo._tid, w1, w2, w3, w4, w5, w6, kind, speed_int, clock)
		return
	end
	for i = 2, #lfo do
		host_call_id(ACT.LfoSet, lfo[i][1], lfo[i][2], w1, w2, w3, w4, w5, w6, kind, speed_int, clock)
	end
end

local ENV_SCHEMA_DEFAULTS = {
	DelayTime = 0, Delay = 0,
	AttackTime = 0, Attack = 0,
	HoldTime = 0, Hold = 0,
	DecayTime = 0, Decay = 0,
	SustainLevel = 1, Sustain = 1,
	ReleaseTime = 0, Release = 0,
	AttackCurve = 0, DecayCurve = 0, ReleaseCurve = 0,
	Bypass = false, Speed = 1, SmoothTime = 0, Smooth = 0,
	Range = 0, VelocityAmount = 0, VelocitySens = 0,
	DynamicRange = 1, Depth = 1, Retrigger = true, NoteOffRetrigger = false,
	InvertVelocity = false, KeyToAttack = 0, KeyToDecay = 0,
	VelToAttack = 0, VelToDecay = 0, Punch = false, ManualTrigger = false,
}
local ENV_SCHEMA_KEYS = {
	"DelayTime", "AttackTime", "HoldTime", "DecayTime", "SustainLevel", "ReleaseTime",
	"AttackCurve", "DecayCurve", "ReleaseCurve", "VelocityAmount", "DynamicRange", "Bypass",
}
local LFO_SCHEMA_DEFAULTS = {
	Freq = 0.5, Rate = 0.5, Frequency = 0.5, Speed = 0.5,
	WaveFormType = 0, Waveform = 0, WaveForm = 0,
	DelayTime = 0, FadeTime = 0, Delay = 0, RiseTime = 0,
	Phase = 0, Depth = 1, Smooth = 0, PulseWidth = 0.5,
	SyncToHost = false, Retrigger = true, Bipolar = true, Invert = false,
	Bypass = false, NumSteps = 16, ManualTrigger = false,
}
local LFO_SCHEMA_KEYS = {
	"Freq", "Rate", "WaveFormType", "DelayTime", "Phase", "Depth", "SyncToHost", "Retrigger", "Bipolar", "Bypass",
}
local BUS_SCHEMA_DEFAULTS = {
	Gain = 1, Pan = 0, Tune = 0, CoarseTune = 0, FineTune = 0, Pitch = 0,
	Bypass = false, Mute = false, Solo = false,
}
local BUS_SCHEMA_KEYS = { "Gain", "Pan", "Tune", "CoarseTune", "FineTune", "Bypass", "Mute", "Solo" }
local KG_SCHEMA_DEFAULTS = {
	Gain = 1, Pan = 0, Tune = 0, CoarseTune = 0, FineTune = 0, Pitch = 0,
	LowKey = 0, HighKey = 127, LowVelocity = 1, HighVelocity = 127,
	Polyphony = 32, ExclusiveGroup = 0, TriggerRule = 0,
	Bypass = false, Mute = false,
}
local KG_SCHEMA_KEYS = {
	"Gain", "Pan", "Tune", "CoarseTune", "FineTune", "LowKey", "HighKey", "LowVelocity", "HighVelocity", "Bypass", "Mute",
}
local OSC_SCHEMA_DEFAULTS = {
	Gain = 1, Pan = 0, Pitch = 0, CoarseTune = 0, FineTune = 0, BaseNote = 60,
	SampleStart = 0, StartOffset = 0, LoopStart = 0, LoopEnd = 0, LoopCrossfade = 0, LoopMode = 0,
	NoteTracking = true, Reverse = false, Bypass = false, Mute = false,
}
local OSC_SCHEMA_KEYS = {
	"Gain", "Pan", "Pitch", "CoarseTune", "FineTune", "BaseNote", "SampleStart", "StartOffset", "LoopMode", "Reverse", "Bypass", "Mute",
}

default_param_for_fields = function(fields, name, list_keys)
	if type(fields) ~= "table" then
		return list_keys and EMPTY or nil
	end
	if fields.env then
		if list_keys then return ENV_SCHEMA_KEYS end
		local tag = fields.env[1]
		if (name == "HoldTime" or name == "Hold") and tag == "AHD" then
			return 1
		end
		if (name == "DecayTime" or name == "Decay") and (tag == "AHD" or tag == "AttackDecayEnv") then
			return 0.1
		end
		return ENV_SCHEMA_DEFAULTS[name]
	end
	if fields.lfo then
		if list_keys then return LFO_SCHEMA_KEYS end
		local steps = fields.lfo[1] == "StepEnvelope"
		if steps and (name == "Freq" or name == "Rate" or name == "Frequency" or name == "Speed") then
			return 0.25
		end
		if steps and name == "Retrigger" then
			return false
		end
		return LFO_SCHEMA_DEFAULTS[name]
	end
	if fields.fx or fields.knobs then
		if list_keys then
			local keys = { "Bypass" }
			for k in pairs(fields.knobs or EMPTY) do
				table.insert(keys, k)
			end
			return keys
		end
		if name == "Bypass" then return false end
		if fields.knobs and fields.knobs[name] ~= nil then return 0 end
		return nil
	end
	if fields.group ~= nil or fields.oscillators ~= nil then
		if list_keys then return KG_SCHEMA_KEYS end
		return KG_SCHEMA_DEFAULTS[name]
	end
	local parent_f = type(fields.parent) == "userdata" and fields_of(fields.parent) or nil
	if (parent_f and parent_f.oscillators ~= nil) or (fields.params and fields.params.SamplePath ~= nil) then
		if list_keys then return OSC_SCHEMA_KEYS end
		return OSC_SCHEMA_DEFAULTS[name]
	end
	if fields.layers ~= nil or fields.keygroups ~= nil or fields.bus ~= nil or fields.db ~= nil then
		if list_keys then return BUS_SCHEMA_KEYS end
		return BUS_SCHEMA_DEFAULTS[name]
	end
	return list_keys and EMPTY or nil
end

local Element = {}
local function lookup_element_param(self, name)
	local p = self.params
	local v = p[name]
	if v ~= nil then
		return v
	end
	local fields = fields_of(self)
	local aliases = (fields.env and ENV_PARAM_ALIASES[name]) or (fields.lfo and LFO_PARAM_ALIASES[name])
	if aliases then
		for _, alt in ipairs(aliases) do
			if p[alt] ~= nil then
				return p[alt]
			end
		end
	end
	return default_param_for_fields(fields, name, false)
end

function Element.getParameter(self, name)
	return lookup_element_param(self, name)
end
function Element.hasParameter(self, name)
	return lookup_element_param(self, name) ~= nil
end
-- An insert's `Bypass`, a Gain insert's `Volume` and the numbers its format
-- mapped (`knobs`) reach the effect the engine plays for it (`fx`: where,
-- group or bus, slot).
local function write_effect_knobs(at, index, slot, knobs, name, value)
	-- Modelled effects map each attribute name to its integer knob index;
	-- legacy/synthetic entries map to `{ {control, x1, y1, ...}, ... }`.
	local x = type(value) == "boolean" and (value and 1 or 0) or tonumber(value)
	local entry = x and (knobs or EMPTY)[name]
	if not entry then
		return false
	end
	if type(entry) == "number" then
		host_call("EffectKnob", at, index, slot, entry, x)
		return true
	end
	for _, knob in ipairs(entry) do
		local y = knob[3]
		if x >= knob[#knob - 1] then
			y = knob[#knob]
		else
			for i = 4, #knob - 1, 2 do
				if x < knob[i] then
					local x0, y0, x1, y1 = knob[i - 2], knob[i - 1], knob[i], knob[i + 1]
					y = x <= x0 and y0 or y0 + (y1 - y0) * (x - x0) / (x1 - x0)
					break
				end
			end
		end
		host_call("EffectField", at, index, slot, knob[1], math.floor(y * 1000 + 0.5))
	end
	return true
end

local OSC_PARAMS = {
	BaseNote = 0,
	CoarseTune = 1,
	FineTune = 2,
	Pitch = 3,
	Gain = 4,
	Reverse = 5,
	SampleStart = 6,
	LoopStart = 7,
	LoopEnd = 8,
	Bypass = 9,
	LoopCrossfade = 10,
	NoteTracking = 11,
	StartOffset = 12,
	SampleEnd = 13,
	LoopMode = 14,
	Mute = 15,
	Pan = 16,
}

local KG_PARAMS = {
	LowKey = 0,
	HighKey = 1,
	LowVelocity = 2,
	HighVelocity = 3,
	Tune = 4,
	CoarseTune = 5,
	FineTune = 6,
	Gain = 7,
	Pan = 8,
	Polyphony = 9,
	ExclusiveGroup = 10,
	TriggerRule = 11,
	Mute = 12,
	Bypass = 13,
	Mode = 14,
	Drive = 15,
	Morph = 16,
	Freq = 17,
	DelayTime = 18,
	Width = 19,
	DampingLow = 20,
	DampingHigh = 21,
	NormalizePower = 22,
	Gain_1_1 = 23,
	Gain_1_2 = 24,
	Gain_2_1 = 25,
	Gain_2_2 = 26,
}

__dropped_params = {}
__dropped_param_count = 0
local function record_dropped_param(self, name)
	local key = tostring(self:getType()) .. "." .. tostring(name)
	__dropped_params[key] = (__dropped_params[key] or 0) + 1
	__dropped_param_count = __dropped_param_count + 1
	if __record_dropped_param then
		__record_dropped_param()
	end
	if __lua_strict and __host then
		host_call("Message", "dropped setParameter: " .. key)
	end
end

local function runtime_connected()
	return __runtime_connected ~= nil and __runtime_connected()
end

local function to_param_number(value)
	if type(value) == "boolean" then
		return value and 1 or 0
	end
	return tonumber(value)
end

-- Only translated zones identify which sibling groups own an oscillator.
-- An unsupported insert is also a child of the keygroup, never a player.
function _rt.osc_targets(el)
	local f = fields_of(el)
	local kg = f.parent and fields_of(f.parent)
	if not kg or not kg.oscillators or kg.oscillators[f.index] ~= el then return end
	if kg.group_last and kg.group == kg.group_first then
		local owners = (kg.osc_groups or EMPTY)[f.index - 1]
		return owners and owners[1], owners
	end
	return kg.group
end

-- Sample and mapping swaps complete via a single asynchronous task.
function _rt.sample_group(el)
	local group, owners = _rt.osc_targets(el)
	if owners and #owners > 1 then return nil end
	return group
end

local function effect_target_of(el)
	local f = fields_of(el)
	if type(f.group) == "number" then
		return 0, f.group, _rt.last_group(f)
	elseif type(f.bus) == "number" then
		return 1, f.bus, f.bus
	elseif el == Program then
		return 2, 0, 0
	end
	return nil, nil
end

function _rt.last_effect(fields)
	local fx = fields.fx
	if fx[1] == 0 and fields.parent then
		local kg = fields_of(fields.parent)
		if kg.group == fx[2] then return _rt.last_group(kg) end
	end
	return fx[2]
end

function Element.setParameter(self, name, value)
	local fields = fields_of(self)
	local was = lookup_element_param(self, name)
	self.params[name] = value
	local aliases = (fields.env and ENV_PARAM_ALIASES[name]) or (fields.lfo and LFO_PARAM_ALIASES[name])
	if aliases then
		for _, alt in ipairs(aliases) do
			if alt ~= name then
				local alt_was = self.params[alt]
				self.params[alt] = value
				if alt_was ~= value and __watch then
					__watch(self, alt)
				end
			end
		end
	end
	if was ~= value and __watch then
		__watch(self, name)
	end
	if name == "Name" or name == "DisplayName" then
		return
	end
	local env = fields.env
	if env and ENVELOPE_PARAMS[name] then
		if ENV_ENGINE_PARAMS[name] and (tonumber(value) or type(value) == "boolean") then
			set_envelope(self.params, env)
		else
			record_dropped_param(self, name)
		end
		return
	end
	local lfo = fields.lfo
	if lfo and is_lfo_param(name) then
		if LFO_ENGINE_PARAMS[name] then
			set_lfo(self.params, lfo)
		elseif not (_rt.lfo_ext[name] or (type(name) == "string" and string.match(name, "^Level%d+$") ~= nil)) then
			record_dropped_param(self, name)
		end
		return
	end
	local line = fields.line
	if line and set_line(line, name, value) then
		return
	end
	local rack_mix = fields.rack_mix
	if name == "Mix" and rack_mix and tonumber(value) then
		local wet = math.clamp(tonumber(value), 0, 1)
		host_call("EffectGain", 1, rack_mix[1], 0, math.floor(wet * 1e6 + 0.5))
		host_call("EffectGain", 1, rack_mix[2], 0, math.floor((1 - wet) * 1e6 + 0.5))
		return
	end
	local routed = fields.routed_knobs
	if routed then
		local hit = false
		for i = 2, #routed do
			if write_effect_knobs(1, routed[1], routed[i][1], routed[i][2], name, value) then
				hit = true
			end
		end
		if hit then
			return
		end
	end
	local fx = fields.fx
	if not fx then
		local forwarded = false
		if type(fields.group) == "number" then
			local code = KG_PARAMS[name]
			if code ~= nil then
				local n = to_param_number(value)
				if n ~= nil then
					if _rt.kg_impl[name] then
						forwarded = true
						if runtime_connected() then
							for group = fields.group, _rt.last_group(fields) do
								__runtime_kg_param(group, code, n)
							end
						end
					end
				end
			end
		else
			local group, owners = _rt.osc_targets(self)
			if type(group) == "number" then
				if name == "SamplePath" and type(value) == "string" then
					forwarded = not owners or #owners == 1
					if forwarded and runtime_connected() then
						local task = loadSample(self, value)
						forwarded = task.__swap_id ~= nil or task.success
					end
				elseif _rt.osc_impl[name] then
					local n = to_param_number(value)
					forwarded = n ~= nil
					if forwarded and runtime_connected() then
						for i = 1, owners and #owners or 1 do
							local target = owners and owners[i] or group
							if not __runtime_osc_param(target, fields.index - 1, OSC_PARAMS[name], n) then
								forwarded = false
							end
						end
					end
				end
			end
		end
		if not forwarded then
			record_dropped_param(self, name)
		end
		return
	end
	local delivered = true
	for target = fx[2], _rt.last_effect(fields) do
		local forwarded = false
		if name == "Bypass" then
			local on = value == true or (type(value) == "number" and value ~= 0)
			host_call("EffectBypass", fx[1], target, fx[3], on and 1 or 0)
			forwarded = true
		elseif name == "Volume" and type(value) == "number" then
			host_call("EffectGain", fx[1], target, fx[3], math.floor(value * 1e6 + 0.5))
			forwarded = true
		end
		-- A number its response is prepared by: prepared again off the audio thread.
		local knob = (fields.impulse or EMPTY)[name]
		if knob and tonumber(value) then
			host_call("ImpulseKnob", fx[1], target, fx[3], knob, math.floor(tonumber(value) * 1e6 + 0.5))
			forwarded = true
		end
		if write_effect_knobs(fx[1], target, fx[3], fields.knobs, name, value) then
			forwarded = true
		end
		if (fields.dynamic or not forwarded) and runtime_connected() then
			local n = to_param_number(value)
			if n ~= nil then
				forwarded = __runtime_effect_param(fx[1], target, fx[3], name, n)
			end
		end
		delivered = delivered and forwarded
	end
	if not delivered then
		record_dropped_param(self, name)
	end
end

local element
-- One past an element's connections on a parameter is an element that keeps
-- what it is set to.
local blank_connections = {
	__index = function(l, i)
		local c = element()
		c.params.Ratio = 0
		rawset(l, i, c)
		return c
	end,
}
-- The connections on parameter `name`, in order; one list per name.
function Element.getParameterConnections(self, name)
	local fields = fields_of(self)
	local cache = fields[CONNECTIONS]
	if not cache then
		cache = {}
		fields[CONNECTIONS] = cache
	end
	local list = cache[name]
	if list then
		return list
	end
	list = {}
	for _, i in ipairs(fields[LINKS] or EMPTY) do
		local c = tree.connections and tree.connections[i]
		if c and c[2] == name then
			table.insert(list, setmetatable(c, Connection))
		end
	end
	cache[name] = setmetatable(list, blank_connections)
	return list
end

-- Async task handle classes: every async operation returns a task table whose
-- `:cancel()` marks it cancelled, notifies the host runtime channel if it owns
-- an in-flight swap ID, and suppresses any deferred completion callback.
local pending_swaps = {}
local pending_swap_count = 0

local function cancel_task(self)
	if type(self) ~= "table" then
		return
	end
	self.cancelled = true
	local swap_id = self.__swap_id
	if swap_id then
		self.__swap_id = nil
		local entry = pending_swaps[swap_id]
		if entry then
			pending_swaps[swap_id] = nil
			pending_swap_count = math.max(0, pending_swap_count - 1)
			if type(entry.target) == "userdata" then
				local f = fields_of(entry.target)
				f.loadingStatus = math.max(0, (f.loadingStatus or 1) - 1)
			end
		end
		if __runtime_cancel_task then
			__runtime_cancel_task(swap_id)
		end
	end
end

local function task_class()
	local cls = {}
	cls.__index = cls
	return cls
end

AsyncTask = task_class()
AsyncBrowseForFileTask = task_class()
AsyncDataLoadTask = task_class()
AsyncDataSaveTask = task_class()
AsyncListFilesTask = task_class()
AsyncMidiFileLoadTask = task_class()

function AsyncTask:cancel()
	cancel_task(self)
end
function AsyncBrowseForFileTask:cancel()
	cancel_task(self)
end
function AsyncDataLoadTask:cancel()
	cancel_task(self)
end
function AsyncDataSaveTask:cancel()
	cancel_task(self)
end
function AsyncListFilesTask:cancel()
	cancel_task(self)
end
function AsyncMidiFileLoadTask:cancel()
	cancel_task(self)
end

local function make_task(cls, fields)
	local t = fields or {}
	t.cancelled = false
	return setmetatable(t, cls or AsyncTask)
end

-- Dynamic effect chain mutations on an element's inserts container.
function _rt.effect_op(parent, op, a, b, name)
	if not runtime_connected() then return end
	local kind, first, last = effect_target_of(parent)
	if kind == nil then return end
	for target = first, last do
		if not __runtime_effect_op(kind, target, op, a, b, name) then
			record_dropped_param(parent, "EffectChain")
		end
	end
end

local function reindex_inserts(list, parent)
	local tk, ti = effect_target_of(parent)
	for i, child in ipairs(list) do
		local f = fields_of(child)
		f.index = i
		f.parent = parent
		f.dynamic = true
		if f.fx and tk ~= nil and f.fx[1] == tk and f.fx[2] == ti then
			f.fx[3] = i - 1
		end
	end
end

function Element.insertEffect(self, effectType, index)
	local list = self.inserts
	local name = tostring(effectType or "Effect")
	local fx = element({ params = { Name = name, Type = name, Bypass = "0" } })
	local pos = tonumber(index)
	if pos then
		pos = math.max(1, math.min(#list + 1, math.floor(pos)))
		table.insert(list, pos, fx)
	else
		pos = #list + 1
		table.insert(list, fx)
	end
	local tk, ti = effect_target_of(self)
	if tk ~= nil then
		local f = fields_of(fx)
		f.fx = { tk, ti, pos - 1 }
		f.dynamic = true
		_rt.effect_op(self, 0, pos - 1, 0, name)
	end
	reindex_inserts(list, self)
	return fx
end

function Element.removeEffect(self, target)
	local list = self.inserts
	local idx = tonumber(target)
	if idx then
		idx = math.floor(idx)
	elseif type(target) == "userdata" then
		for i, item in ipairs(list) do
			if item == target then
				idx = i
				break
			end
		end
	end
	if not idx or idx < 1 or idx > #list then
		return false
	end
	local removed = table.remove(list, idx)
	local fields = fields_of(removed)
	local fx = fields.fx
	if fx then
		for target = fx[2], _rt.last_effect(fields) do
			host_call("EffectBypass", fx[1], target, fx[3], 1)
		end
	end
	_rt.effect_op(self, 1, idx - 1, 0, "")
	reindex_inserts(list, self)
	return true
end

function Element.moveEffect(self, from, to)
	local list = self.inserts
	local f = math.floor(tonumber(from) or 0)
	local t = math.floor(tonumber(to) or 0)
	if f < 1 or f > #list or t < 1 or t > #list then
		return false
	end
	if f ~= t then
		local item = table.remove(list, f)
		table.insert(list, t, item)
		_rt.effect_op(self, 2, f - 1, t - 1, "")
		reindex_inserts(list, self)
	end
	return true
end

function Element.loadImpulse(self, path, done)
	return loadImpulse(self, path, done)
end

function Element.getSliceInfo(self)
	local fields = fields_of(self)
	local p = fields.params or EMPTY
	local base_key = math.floor(tonumber(p.BaseNote) or 60)
	local tempo = tonumber(p.Tempo) or getTempo()
	if fields.slices and #fields.slices > 0 then
		local out = {}
		for i, s in ipairs(fields.slices) do
			local st = s.start or 0
			local len = s.length or 0
			out[i] = {
				index = i,
				start = st,
				endPos = st + len,
				length = len,
				key = base_key + i - 1,
				tempo = tempo,
			}
		end
		return out
	end
	local count = math.max(0, math.floor(tonumber(p.NumSlices) or 0))
	local frames = math.max(0, math.floor(tonumber(fields.sampleFrames or p.SampleLength) or 0))
	local slices = {}
	for i = 1, count do
		local start = count > 0 and math.floor((i - 1) * frames / count) or 0
		local stop = count > 0 and math.floor(i * frames / count) or 0
		slices[i] = {
			index = i,
			start = start,
			endPos = stop,
			length = math.max(0, stop - start),
			key = base_key + i - 1,
			tempo = tempo,
		}
	end
	return slices
end

function Element.getNumZones(self)
	local fields = fields_of(self)
	if type(fields.numZones) == "number" then
		return fields.numZones
	end
	if fields.zones then
		return #fields.zones
	end
	local path = fields.params and fields.params.SamplePath
	return (type(path) == "string" and path ~= "") and 1 or 0
end

function Element.getLoadingStatus(self)
	return fields_of(self).loadingStatus or 0
end

-- Pending async runtime swaps (loadSample / loadMapping / setPlaybackOptions),
-- pumped by one shared coroutine so burst reloads never exhaust task slots.
local swap_pumper_active = false
local poll_slices = {}

local function finish_swap(id, ok, frames, rate, num_zones, num_slices)
	local entry = pending_swaps[id]
	if not entry then
		return
	end
	pending_swaps[id] = nil
	pending_swap_count = math.max(0, pending_swap_count - 1)
	local target = entry.target
	if type(target) == "userdata" then
		local f = fields_of(target)
		f.loadingStatus = math.max(0, (f.loadingStatus or 1) - 1)
		if ok then
			if frames and frames > 0 then
				f.sampleFrames = frames
				f.sampleRate = rate
				f.sampleInfo = nil
			end
			if entry.kind == "mapping" and num_zones and num_zones > 0 then
				f.numZones = num_zones
			end
			if num_slices and num_slices > 0 then
				local slices = {}
				for i = 1, num_slices do
					local st = poll_slices[i] or 0
					local nx = (i < num_slices and poll_slices[i + 1]) or frames or st
					slices[i] = { index = i, start = st, length = math.max(0, nx - st) }
				end
				f.slices = slices
				if f.params then
					f.params.NumSlices = num_slices
				end
			end
		end
	end
	local task = entry.task
	task.__swap_id = nil
	task.success = ok == true
	if not task.cancelled and type(entry.done) == "function" then
		entry.done(task)
	end
end

local function pump_swaps()
	while pending_swap_count > 0 do
		local batch = 0
		while batch < 512 do
			local id, ok, frames, rate, num_zones, num_slices = __runtime_poll(poll_slices)
			if not id then
				break
			end
			batch = batch + 1
			finish_swap(id, ok, frames, rate, num_zones, num_slices)
		end
		if pending_swap_count > 0 then
			wait(1)
		end
	end
	swap_pumper_active = false
end

local function register_swap(id, target, kind, done)
	local task = make_task(AsyncTask, { success = false, __swap_id = id })
	pending_swaps[id] = { task = task, done = done, target = target, kind = kind }
	pending_swap_count = pending_swap_count + 1
	if not swap_pumper_active then
		swap_pumper_active = true
		spawn(pump_swaps)
	end
	return task
end

function _rt.failed_task(done)
	local task = make_task(AsyncTask, { success = false })
	if type(done) == "function" then done(task) end
	return task
end

function Element.loadMapping(self, path, done)
	local fields = fields_of(self)
	if fields.group and _rt.last_group(fields) ~= fields.group then return _rt.failed_task(done) end
	local g = fields.group or _rt.sample_group(self)
	if runtime_connected() and type(g) == "number" and type(path) == "string" then
		local slot = (fields.index or 1) - 1
		local id = __runtime_load_mapping(g, slot, path)
		if id and id > 0 then
			fields.mappingPath = path
			fields.loadingStatus = (fields.loadingStatus or 0) + 1
			return register_swap(id, self, "mapping", done)
		end
	end
	return _rt.failed_task(done)
end

local function purge_groups(fields, mode)
	if type(fields.group) ~= "number" then return false end
	for group = fields.group, _rt.last_group(fields) do
		host_call("PurgeGroup", group, mode)
	end
	return true
end

local function purge_targets(self, mode, zones)
	local fields = fields_of(self)
	local first, owners = _rt.osc_targets(self)
	if fields.group then first = fields.group end
	if type(first) ~= "number" then return end
	local count = owners and #owners or ((_rt.last_group(fields) or first) - first + 1)
	for i = 1, count do
		local group = owners and owners[i] or first + i - 1
		if zones then
			for _, z in ipairs(zones) do
				local idx = math.floor(tonumber(z) or 0)
				if idx >= 1 then host_call("PurgeGroup", group, mode, idx - 1) end
			end
		else
			host_call("PurgeGroup", group, mode)
		end
	end
end

local function set_element_purged(self, purged)
	fields_of(self).purged = purged
	purge_targets(self, purged and 0 or 1)
end

local function update_zone_purge(self, zones, purge)
	local fields = fields_of(self)
	if type(zones) ~= "table" or #zones == 0 then
		fields.purgedZones = nil
		set_element_purged(self, purge)
		return
	end
	local map = fields.purgedZones
	if not map then
		map = {}
		fields.purgedZones = map
	end
	local mode = purge and 0 or 1
	local dispatched_per_zone = false
	for _, z in ipairs(zones) do
		local idx = math.floor(tonumber(z) or 0)
		if idx >= 1 then
			map[idx] = purge or nil
			local zobj = fields.zones and fields.zones[idx]
			local zg = type(zobj) == "table" and zobj.group or (type(zobj) == "userdata" and fields_of(zobj).group)
			if type(zg) == "number" then
				host_call("PurgeGroup", zg, mode)
				dispatched_per_zone = true
			elseif fields.keygroups and fields.keygroups[idx] then
				dispatched_per_zone = purge_groups(fields_of(fields.keygroups[idx]), mode) or dispatched_per_zone
			end
		end
	end
	local total = self:getNumZones()
	if total <= 0 then
		if not dispatched_per_zone then
			set_element_purged(self, purge)
		end
		return
	end
	local count = 0
	for _ in pairs(map) do
		count = count + 1
	end
	if not dispatched_per_zone then
		purge_targets(self, mode, zones)
	end
	if count >= total then
		fields.purged = true
	elseif fields.purged then
		fields.purged = false
	end
end

function Element.purgeZones(self, zones)
	update_zone_purge(self, zones, true)
end

function Element.unpurgeZones(self, zones)
	update_zone_purge(self, zones, false)
end

function Element.waitForLoading(self)
	while self:getLoadingStatus() ~= 0 do
		wait(1)
	end
end

function Element.getParameterDefinitions(self)
	return self.parameterDefinitions
end

function Element.getName(self)
	local fields = fields_of(self)
	return (fields.params and fields.params.Name) or fields.name or ""
end

function Element.setName(self, name)
	local fields = fields_of(self)
	fields.params = fields.params or {}
	fields.params.Name = tostring(name or "")
	fields.name = fields.params.Name
end

function Element.getDisplayName(self)
	local fields = fields_of(self)
	local p = fields.params
	return (p and (p.DisplayName or p.Name)) or fields.name or ""
end

function Element.setDisplayName(self, name)
	local fields = fields_of(self)
	fields.params = fields.params or {}
	fields.params.DisplayName = tostring(name or "")
end

function Element.getType(self)
	local fields = fields_of(self)
	return fields.kind or fields.type or "Element"
end

function Element.isBypassed(self)
	return self:getParameter("Bypass") == true
end

function Element.setBypassed(self, bypassed)
	self:setParameter("Bypass", bypassed == true)
end

function Element.isMuted(self)
	return self:getParameter("Mute") == true
end

function Element.setMuted(self, muted)
	self:setParameter("Mute", muted == true)
end

function Element.getChildren(self)
	return self.synthChildren
end

function Element.getLayers(self)
	return self.layers
end

function Element.getKeygroups(self)
	return self.keygroups
end

function Element.getOscillators(self)
	return self.oscillators
end

function Element.getInserts(self)
	return self.inserts
end

function Element.getModulations(self)
	return self.modulations
end

local function container_list(fields, key)
	if key == "modulations" then
		return fields._modulations_list or fields.modulations or EMPTY
	end
	return fields[key] or EMPTY
end

local function find_child(list, name)
	if type(list) ~= "table" then return nil end
	if type(name) == "number" then return list[name] end
	for _, item in ipairs(list) do
		local p = fields_of(item).params
		if p and (p.Name == name or p.DisplayName == name) then
			return item
		end
	end
	return nil
end

function Element.findOscillator(self, name)
	return find_child(self.oscillators, name)
end

function Element.findFilter(self, name)
	return find_child(self.inserts, name)
end

function Element.findModulator(self, name)
	return find_child(container_list(fields_of(self), "modulations"), name)
end

local PATH_CONTAINERS = {
	layers = { "layers", "Layer" },
	layer = { "layers", "Layer" },
	keygroups = { "keygroups", "Keygroup" },
	keygroup = { "keygroups", "Keygroup" },
	oscillators = { "oscillators", "Oscillator" },
	oscillator = { "oscillators", "Oscillator" },
	inserts = { "inserts", "Insert" },
	effects = { "inserts", "Effect" },
	fx = { "inserts", "Effect" },
	auxs = { "auxs", "Aux" },
	aux = { "auxs", "Aux" },
	busses = { "auxs", "Bus" },
	modulations = { "modulations", "Modulation" },
	modulators = { "modulations", "Modulation" },
	eventprocessors = { "eventProcessors", "EventProcessor" },
	busrouters = { "busRouters", "BusRouter" },
	sends = { "busRouters", "Send" },
}

local DIRECT_CHILD_LISTS = {
	{ "layers", "Layer" },
	{ "keygroups", "Keygroup" },
	{ "oscillators", "Oscillator" },
	{ "modulations", "Modulation" },
	{ "inserts", "Insert" },
	{ "auxs", "Aux" },
	{ "eventProcessors", "EventProcessor" },
	{ "busRouters", "BusRouter" },
}

local function seg_glob_pattern(seg)
	local escaped = string.gsub(seg, "([%^%$%(%)%%%.%[%]%+%-%?%*])", function(ch)
		if ch == "*" then return ".*" end
		if ch == "?" then return "." end
		return "%" .. ch
	end)
	return "^" .. escaped .. "$"
end

local function child_matches_seg(child, idx, label, seg, pat, idx_num)
	if seg == "*" then
		return true
	end
	if idx_num ~= nil and idx == idx_num then
		return true
	end
	local f = type(child) == "userdata" and fields_of(child) or child
	local p = type(f) == "table" and f.params or nil
	local cname = p and p.Name
	local dname = p and p.DisplayName
	local kind = type(child) == "userdata" and child:getType() or nil
	local syn1 = label and (label .. " " .. tostring(idx)) or nil
	local syn0 = label and (label .. " " .. tostring(idx - 1)) or nil
	local syn1c = label and (label .. tostring(idx)) or nil
	local syn0c = label and (label .. tostring(idx - 1)) or nil
	local idx_str = tostring(idx)
	if pat then
		return (type(cname) == "string" and string.match(cname, pat) ~= nil)
			or (type(dname) == "string" and string.match(dname, pat) ~= nil)
			or (type(kind) == "string" and string.match(kind, pat) ~= nil)
			or (syn1 ~= nil and string.match(syn1, pat) ~= nil)
			or (cname == nil and dname == nil and syn0 ~= nil and string.match(syn0, pat) ~= nil)
			or (syn1c ~= nil and string.match(syn1c, pat) ~= nil)
			or string.match(idx_str, pat) ~= nil
	end
	if cname == seg or dname == seg then
		return true
	end
	if cname == nil and dname == nil then
		if syn1 == seg or syn0 == seg or syn1c == seg or syn0c == seg or kind == seg then
			return true
		end
	elseif syn1 == seg or kind == seg then
		return true
	end
	return false
end

function __resolve_elements(path)
	if not Program or type(path) ~= "string" then
		return EMPTY
	end
	local norm = string.gsub(path, "\\", "/")
	local parts = {}
	for part in string.gmatch(norm, "[^/]+") do
		if part ~= "" and part ~= "." then
			table.insert(parts, part)
		end
	end
	local start = 1
	if parts[1] == "$Program" or parts[1] == "Program" then
		start = 2
	end
	local nodes = { { kind = "el", el = Program } }
	for s = start, #parts do
		local seg = parts[s]
		local bracket_idx = string.match(seg, "^%[(%d+)%]$")
		local idx_num = tonumber(bracket_idx or (string.match(seg, "^%d+$") and seg or nil))
		local has_glob = seg ~= "*" and (string.find(seg, "*", 1, true) ~= nil or string.find(seg, "?", 1, true) ~= nil)
		local pat = has_glob and seg_glob_pattern(seg) or nil
		local cinfo = PATH_CONTAINERS[string.lower(seg)]
		local next_nodes = {}
		for _, node in ipairs(nodes) do
			if node.kind == "el" then
				local el = node.el
				if seg == ".." then
					local parent = type(el) == "userdata" and fields_of(el).parent or nil
					if parent then
						table.insert(next_nodes, { kind = "el", el = parent })
					end
				elseif cinfo and type(el) == "userdata" then
					local list = container_list(fields_of(el), cinfo[1])
					table.insert(next_nodes, { kind = "list", list = list, label = cinfo[2] })
				elseif type(el) == "userdata" then
					local f = fields_of(el)
					if seg == "*" then
						local primary = f.layers or f.keygroups or f.oscillators
						if type(primary) == "table" and #primary > 0 then
							for _, child in raw_ipairs(primary) do
								table.insert(next_nodes, { kind = "el", el = child })
							end
						else
							for _, pair in raw_ipairs(DIRECT_CHILD_LISTS) do
								for _, child in raw_ipairs(container_list(f, pair[1])) do
									table.insert(next_nodes, { kind = "el", el = child })
								end
							end
						end
					else
						for _, pair in raw_ipairs(DIRECT_CHILD_LISTS) do
							local list = container_list(f, pair[1])
							if type(list) == "table" then
								for idx, child in raw_ipairs(list) do
									if child_matches_seg(child, idx, pair[2], seg, pat, idx_num) then
										table.insert(next_nodes, { kind = "el", el = child })
									end
								end
							end
						end
					end
				end
			elseif node.kind == "list" then
				for idx, child in raw_ipairs(node.list) do
					if child_matches_seg(child, idx, node.label, seg, pat, idx_num) then
						table.insert(next_nodes, { kind = "el", el = child })
					end
				end
			end
		end
		nodes = next_nodes
		if #nodes == 0 then
			return EMPTY
		end
	end
	local out, seen = {}, {}
	for _, node in ipairs(nodes) do
		if node.kind == "el" and node.el ~= nil and not seen[node.el] then
			seen[node.el] = true
			table.insert(out, node.el)
		end
	end
	return out
end

__missing_element_keys = {}
local warned_missing_keys = {}

local function element_index(e, key)
	local fields = fields_of(e)
	local value = fields[key]
	if value ~= nil then
		return value
	end
	value = Element[key]
	if value then
		return value
	end
	if key == "sends" then
		return e.busRouters
	end
	if key == "synthChildren" then
		return fields.layers or fields.keygroups or fields.oscillators or EMPTY
	end
	if is_container[key] then
		local list = {}
		fields[key] = list
		return list
	end
	-- A sample oscillator's sample, as UVIWorkstation 4.0.9 builds it
	-- ([ref]: name, type, channels, ..., basenote, finetune, loops).
	-- ponytail: name, basenote and finetune only; the rest when a script reads them.
	local path = fields.params and fields.params.SamplePath
	if key == "sampleInfo" and type(path) == "string" and path ~= "" then
		local p = fields.params
		local info = {
			name = string.match(path, "[^/\\]*$"),
			basenote = p.BaseNote,
			finetune = p.FineTune,
			length = fields.sampleFrames or 0,
			sampleRate = fields.sampleRate or getSamplingRate(),
		}
		fields.sampleInfo = info
		return info
	end
	if key == "looplabInfo" then
		local p = fields.params or EMPTY
		local info = {
			numSlices = math.max(0, math.floor(tonumber(p.NumSlices) or 0)),
			tempo = tonumber(p.Tempo) or 120,
			beats = tonumber(p.NumBeats) or 0,
		}
		fields.looplabInfo = info
		return info
	end
	if key == "parameterDefinitions" then
		-- Built once: AO asks one element for them on every knob it makes.
		local list = definitions(fields)
		fields.parameterDefinitions = list
		return list
	end
	if key ~= nil then
		local k = tostring(key)
		__missing_element_keys[k] = true
		if __host and not warned_missing_keys[k] then
			warned_missing_keys[k] = true
			host_call("Message", "Element." .. k .. " is not implemented")
		end
	end
	return noop
end

local CONTAINER_KINDS = {
	layers = "Layer",
	keygroups = "Keygroup",
	oscillators = "Oscillator",
	inserts = "Effect",
	effects = "Effect",
	busses = "Bus",
	busRouters = "BusRouter",
	modulations = "Modulation",
	eventProcessors = "EventProcessor",
}

local function infer_child_kind(container_key, child)
	if type(child) == "table" then
		if child.kind then
			return child.kind
		end
		if child.type then
			return child.type
		end
		if container_key == "oscillators" then
			local p = child.params
			if p and p.SamplePath ~= nil then
				return "SampleOscillator"
			end
			return "Oscillator"
		end
		if container_key == "modulations" then
			if child.env and child.env[1] then
				return child.env[1]
			end
			if child.lfo and child.lfo[1] then
				return child.lfo[1]
			end
			if child.mod then
				return "Macro"
			end
		end
		if container_key == "inserts" or container_key == "effects" then
			local p = child.params
			if p and type(p.Type) == "string" and p.Type ~= "" then
				return p.Type
			end
		end
	end
	return CONTAINER_KINDS[container_key]
end

-- Macros the engine reads live, and their setter ([`set_macro`]).
local macros, set_macro = {}, nil
__target_lists = {}
local function register_target_list(tbl)
	if tbl and #tbl >= 2 and tbl._tid == nil then
		local id = #__target_lists + 1
		__target_lists[id] = tbl
		tbl._tid = id
	end
end
function element(node, default_kind)
	node = node or {}
	register_target_list(node.env)
	register_target_list(node.lfo)
	-- The format's params, converted in place.
	local params = node.params or {}
	for name, text in pairs(params) do
		local n = tonumber(text)
		if flags[name] then
			params[name] = n ~= nil and n ~= 0
		else
			params[name] = n or text
		end
	end
	local fields = {
		params = params,
		group = node.group or false,
		group_first = node.group_last and node.group,
		group_last = node.group_last,
		osc_groups = node.osc_groups,
		bus = node.bus or false,
		dry = node.dry or false,
		name = params.Name,
		displayName = params.DisplayName,
		mod = node.mod,
		fx = node.fx,
		knobs = node.knobs,
		routed_knobs = node.routed_knobs,
		rack_mix = node.rack_mix,
		impulse = node.impulse,
		line = node.line,
		env = node.env,
		lfo = node.lfo,
		slices = node.slices,
		numZones = node.numZones,
		zones = node.zones,
		kind = node.kind or node.type or default_kind,
		[LINKS] = node.links,
	}
	local e = newproxy(true)
	local meta = getmetatable(e)
	meta.__index = element_index
	meta.__newindex = fields
	for _, key in raw_ipairs(containers) do
		local children = node[key]
		if children and #children > 0 then
			local list = {}
			for i, child in raw_ipairs(children) do
				local c = element(child, infer_child_kind(key, child))
				c.index = i
				c.parent = e
				list[i] = c
			end
			if key == "modulations" then
				local by_name = {}
				for _, m in raw_ipairs(list) do
					local mname = m.params.Name
					if mname ~= nil and mname ~= "" then
						by_name[tostring(mname)] = m
					end
				end
				setmetatable(by_name, {
					__index = list,
					__len = function()
						return #list
					end,
					__list = list,
				})
				fields.modulations = by_name
				fields._modulations_list = list
			else
				fields[key] = list
			end
		end
	end
	if node.mod then
		fields.setParameter = set_macro
		table.insert(macros, e)
		table.insert(__controls, {
			name = params.Name,
			setValue = function(_, v)
				e:setParameter("Value", v)
			end,
		})
	end
	return e
end

local stale = false

-- Calls `f` on `e` and every element under it that has a bus.
local function each_bus(e, f)
	if e.bus then
		f(e)
	end
	local fields = fields_of(e)
	for _, key in raw_ipairs(containers) do
		for _, child in raw_ipairs(container_list(fields, key)) do
			each_bus(child, f)
		end
	end
end

local function decibels(gain)
	return gain and gain > 0 and 20 * math.log10(gain) or -200
end

-- A layer's fader and an aux's or rack chain's gain are their buses'
-- volumes.
local function push_bus(e)
	local off = e.params.Bypass or e.params.Mute
	local db = off and -200 or decibels(e.params.Gain or 1)
	host_call("BusVolume", e.bus, math.floor(db * 1000))
	-- An effect rack's dry bus passes its input while it is bypassed.
	if e.dry then
		host_call("BusVolume", e.dry, off and 0 or -200000)
	end
end

-- A keygroup's group level and pan, under its layer's mute and pan.
local function push_group(lp, kg)
	local kp = kg.params
	local silent = lp.Mute or lp.Bypass or kp.Bypass or kp.Mute
	local db = tree.db + decibels(kp.Gain or 1)
	local pan = math.max(-1, math.min(1, tree.pan + (lp.Pan or 0) + (kp.Pan or 0)))
	local gain, balance = silent and -200000 or math.floor(db * 1000), math.floor(pan * 1000)
	for group = kg.group, _rt.last_group(fields_of(kg)) do
		host_call("GroupVolume", group, gain)
		host_call("GroupPan", group, balance)
	end
end

-- Pushes every group's level when a callback can reach the host.
local function apply_levels()
	if not __host then
		stale = true
		return
	end
	stale = false
	each_bus(Program, push_bus)
	for _, layer in ipairs(Program.layers) do
		for _, kg in ipairs(layer.keygroups) do
			if kg.group then
				push_group(layer.params, kg)
			end
		end
	end
end

-- Pushes what a level change on `e` reaches: its own bus, and the groups
-- under it (a layer's keygroups, or a keygroup itself). Everything else
-- holds the level it was last sent.
local function apply_level(e)
	if stale or not __host then
		apply_levels()
		return
	end
	if e.bus then
		push_bus(e)
	end
	-- Raw fields: a missing key reads as a method or an empty container.
	local fields = fields_of(e)
	local layer = fields.parent
	if layer and (fields_of(layer).keygroups or EMPTY)[fields.index] == e then
		if e.group then
			push_group(layer.params, e)
		end
	else
		for _, kg in ipairs(fields.keygroups or EMPTY) do
			if kg.group then
				push_group(e.params, kg)
			end
		end
	end
end

local levels = { Gain = true, Pan = true, Mute = true, Bypass = true }

local function set_level(self, name, value)
	if levels[name] then
		local was = self.params[name]
		self.params[name] = value
		if was ~= value and __watch then
			__watch(self, name)
		end
		apply_level(self)
		local f = fields_of(self)
		if runtime_connected() and type(f.group) == "number" then
			local code = KG_PARAMS[name]
			if code ~= nil then
				local n = to_param_number(value)
				if n ~= nil then
					for group = f.group, _rt.last_group(f) do
						__runtime_kg_param(group, code, n)
					end
				end
			end
		end
		return
	end
	return Element.setParameter(self, name, value)
end

-- A live macro's `Value` goes to the engine as script modulation `mod`:
-- its position, bipolar or not (kontra-format-uvi matrix.rs).
local function send_macro(e)
	local v = tonumber(e.params.Value) or 0
	host_call("SetEventParArr", ALL_EVENTS, MOD_VALUE, math.floor(v * 1e6 + 0.5), e.mod, 0)
end
function set_macro(self, name, value)
	self.params[name] = value
	-- Before init only the last value counts: init sends every macro's.
	if name == "Value" and __host then
		send_macro(self)
	end
end

local function leveled(e)
	e.setParameter = set_level
	return e
end

Program = element(tree, "Program")
-- The part the program sits in.
Part = element({ params = { MidiChannel = "1", MidiInput = "0", Name = "Part 1" } }, "Part")
Part.program = Program
Program.parent = Part
each_bus(Program, leveled)
for _, layer in ipairs(Program.layers) do
	for _, kg in ipairs(layer.keygroups) do
		leveled(kg)
	end
end
this = setmetatable({ parent = Program, program = Program }, inert)

-- The index of the layer named `name` (its display name or its own).
function findLayer(name)
	for i, layer in ipairs(Program.layers) do
		if layer.params.DisplayName == name or layer.params.Name == name then
			return i
		end
	end
	return nil
end

-- Engine groups a `layer` (index, string name, or layer userdata) plays.
-- Snapshot every time so layer edits take effect on the next call. A nested
-- read from a custom __index cannot clobber the outer snapshot.
local group_scratch = {}
local function layer_groups(layer)
	local l
	if type(layer) == "userdata" then
		l = layer
	elseif type(layer) == "string" then
		local idx = findLayer(layer)
		l = idx and Program.layers[idx] or nil
	elseif type(layer) == "number" then
		l = Program.layers[math.floor(layer)]
	end
	local groups = group_scratch or {}
	group_scratch = nil
	for _, kg in ipairs(l and l.keygroups or EMPTY) do
		local meta = getmetatable(kg)
		local fields = meta and meta.__index == element_index and type(meta.__newindex) == "table" and meta.__newindex
		local first = fields and fields.group or kg.group
		if first then
			for group = first, (fields and _rt.last_group(fields)) or first do
				groups[#groups + 1] = group
			end
		end
	end
	return groups
end

local function set_layer_groups(id, layer, allow, check_input)
	local groups = layer_groups(layer)
	-- A note posted by a sibling is forwarded through later script slots.
	-- It belongs here only if the sender included this layer in its mask.
	if check_input then
		-- A routing-only layer has no group bits. Receive external notes once,
		-- without echoing children already posted by other script slots.
		local included = #groups == 0 and host_call_id(ACT.GetEventPar, id, EVENT_SOURCE) == -1
		for _, group in ipairs(groups) do
			if host_call_id(ACT.GetEventParArr, id, ALLOW_GROUP, group) ~= 0 then
				included = true
				break
			end
		end
		if not included or allow == nil then
			table.clear(groups)
			group_scratch = groups
			return included
		end
	end
	local batch = __host and __group_run and type(id) == "number"
		and id >= -2147483648 and id <= 2147483647 and id % 1 == 0
	local i = 1
	while i <= #groups do
		local first, count = groups[i], 1
		if batch and type(first) == "number" and first >= 0 and first <= 2147483647 and first % 1 == 0 then
			while count < 128 and groups[i + count] == first + count do
				count = count + 1
			end
		end
		if count > 1 then
			__group_run(id, allow == 1, first, count)
		else
			host_call_id(ACT.SetEventParArr, id, ALLOW_GROUP, allow, first)
		end
		i = i + count
	end
	table.clear(groups)
	group_scratch = groups
	return true
end

-- Moves script modulation `id` to `value` over `ramp` ms, for one voice or all.
function sendScriptModulation(id, value, ramp, voice)
	local micros = math.floor(math.max(0, ramp or 0) * 1000)
	host_call_id(ACT.SetEventParArr, voice or ALL_EVENTS, MOD_VALUE, math.floor((value or 0) * 1e6), id, micros)
end

function sendScriptModulation2(id, from, to, ramp, voice)
	sendScriptModulation(id, from, 0, voice)
	sendScriptModulation(id, to, ramp, voice)
end

function wait(ms)
	local co = coroutine.running()
	if co ~= nil then
		_rt.woke_from_release[co] = nil
	end
	if hearing ~= nil then decide() end
	coroutine.yield(math.max(0, ms or 0) * 1000)
end

function getTime()
	local ms = host_call_id(ACT.EngineMs) or 0
	local epoch = _rt.note_cb_epoch
	if epoch > 0 then
		if _rt.note_time_base_ms ~= ms then
			_rt.note_time_base_ms = ms
			_rt.note_time_epoch = epoch
			_rt.note_time_seq = 0
		elseif _rt.note_time_epoch ~= epoch then
			_rt.note_time_epoch = epoch
			_rt.note_time_seq = _rt.note_time_seq + 1
		end
		if _rt.note_time_seq > 0 then
			local eps = math.max(1e-6, math.abs(ms) * 1e-12)
			return ms + _rt.note_time_seq * eps
		end
	end
	return ms
end

-- ponytail: no engine action reports the rate; the engine's default rate
-- until one does (scripts mostly use it for ms/sample conversions).
local DEFAULT_SAMPLE_RATE = 48000
function getSamplingRate()
	if Action.SampleRate and __host then
		local sr = host_call("SampleRate")
		if sr and sr > 0 then
			return sr
		end
	end
	if __runtime_sample_rate then
		local sr = __runtime_sample_rate()
		if sr and sr > 0 then
			return sr
		end
	end
	return DEFAULT_SAMPLE_RATE
end

function getTempo()
	local quarter = host_call_id(ACT.DurationQuarter)
	return quarter and quarter > 0 and 60e6 / quarter or 120
end

function getTimeSignature()
	local num = host_call("SignatureNum")
	local den = host_call("SignatureDenom")
	return (num and num > 0) and num or 4, (den and den > 0) and den or 4
end

function beat2ms(beats)
	return beats * 60000 / getTempo()
end

function ms2beat(ms)
	return ms * getTempo() / 60000
end

function ms2samples(ms)
	return (ms or 0) * getSamplingRate() / 1000
end

function samples2ms(samples)
	return (samples or 0) * 1000 / getSamplingRate()
end

-- Monotonically integrated beats since the engine started across tempo changes.
function getRunningBeatTime()
	local now_ms = getTime()
	local tempo = getTempo()
	if _rt.beat_last_ms == nil or now_ms < _rt.beat_last_ms then
		_rt.beat_acc = now_ms * tempo / 60000
	elseif now_ms > _rt.beat_last_ms then
		_rt.beat_acc = _rt.beat_acc + (now_ms - _rt.beat_last_ms) * tempo / 60000
	end
	_rt.beat_last_ms = now_ms
	return _rt.beat_acc
end

-- The host's song position in beats (960 ticks a beat).
function getBeatTime()
	return (host_call("SongPosition") or 0) / 960
end

function getBeatDuration()
	return beat2ms(1)
end

function getBarDuration()
	local bar = host_call("DurationBar")
	if bar and bar > 0 then
		return bar / 1000
	end
	local num, den = getTimeSignature()
	return getBeatDuration() * num * 4 / den
end

function getCC(cc, channel, input)
	if channel ~= nil or input ~= nil then
		return host_call("Cc", cc or 0, channel or 0, input or 0) or 0
	end
	return host_call("Cc", cc or 0) or 0
end

function getNoteDuration(note)
	local us = host_call("NoteDuration", note or 0)
	return us and us / 1000 or 0
end

function waitBeat(beats)
	wait(beat2ms(beats))
end

function isKeyDown(note)
	return host_call("KeyDown", note) ~= 0
end

function isOctaveKeyDown(note)
	return host_call("KeyDownOct", math.floor(tonumber(note) or 0) % 12) ~= 0
end

-- UVI's: whether the note that started the callback is still down.
function isNoteHeld()
	return host_call("NoteHeld") ~= 0
end

-- UVI's: returns once the note that started the callback is released
-- (`playNote(.., 0)` then `waitForRelease()` then `releaseVoice`).
-- Uses event-driven wakeup via StopWait from `__entries[2]` whenever the
-- host assigns a CallbackId (> 0), avoiding any 1ms polling wakeups.
local waiting_release = {}
function waitForRelease()
	if not isNoteHeld() then
		return
	end
	local id = host_call("EventId")
	local cb = host_call("CallbackId")
	if id and id > 0 and cb and cb > 0 then
		local list = waiting_release[id]
		if not list then
			list = {}
			waiting_release[id] = list
		end
		table.insert(list, cb)
		while isNoteHeld() do
			if hearing ~= nil then decide() end
			coroutine.yield(600000000)
		end
		local co = coroutine.running()
		if co ~= nil then
			_rt.woke_from_release[co] = true
		end
		return
	end
	while isNoteHeld() do
		wait(1)
	end
	local co = coroutine.running()
	if co ~= nil then
		_rt.woke_from_release[co] = true
	end
end

-- UVI's signature (its embedded api): `slice` comes before `oscIndex`, and
-- a duration > 0 releases after that many ms, 0 waits for releaseVoice,
-- -1 (the default) releases with the note that started the callback.
local function resolve_slice_offset_us(layer, oscIndex, slice)
	if not slice or slice < 1 then
		return 0
	end
	local l = type(layer) == "userdata" and layer or (layer and layer ~= -1 and Program.layers[layer]) or Program.layers[1]
	local kgs = l and l.keygroups
	if kgs then
		for _, kg in ipairs(kgs) do
			local osc = kg.oscillators and kg.oscillators[(oscIndex and oscIndex >= 0) and (oscIndex + 1) or 1]
			local slices = osc and fields_of(osc).slices
			local s = slices and slices[math.floor(slice)]
			if s and s.start and s.start > 0 then
				return math.floor(samples2ms(s.start) * 1000)
			end
		end
	end
	return 0
end

local voice_layer = {}
local inactive_layers = {}
local has_inactive_layers = false
local function resolve_layer_index(layer)
	if layer == nil or layer == -1 or layer == 0 then
		return nil
	end
	if type(layer) == "number" then
		return math.floor(layer)
	end
	if type(layer) == "userdata" then
		local idx = fields_of(layer).index
		if type(idx) == "number" then
			return idx
		end
		for i, l in ipairs(Program.layers or EMPTY) do
			if l == layer then
				return i
			end
		end
	end
	if type(layer) == "string" then
		return findLayer(layer)
	end
	return nil
end

local function refresh_inactive_flag()
	has_inactive_layers = next(inactive_layers) ~= nil
end

function addLayerToActiveIds(layerOrId)
	local li = resolve_layer_index(layerOrId)
	if li ~= nil then
		inactive_layers[li] = nil
		refresh_inactive_flag()
	end
end

-- Removes a layer from a running voice's active groups (2-arg UVI 4.0.9 form
-- `removeLayerFromActiveIds(voiceId, layer)`) or excludes a layer from the
-- active layer set used by `playNote` (1-arg form `removeLayerFromActiveIds(layerOrId)`).
function removeLayerFromActiveIds(voiceId, layer)
	if layer ~= nil then
		local vid = tonumber(voiceId)
		if vid and vid > 0 then
			set_layer_groups(vid, layer, 0)
			local li = resolve_layer_index(layer)
			if li ~= nil and voice_layer[vid] == li then
				voice_layer[vid] = nil
			end
		end
		return
	end
	local li = resolve_layer_index(voiceId)
	if li ~= nil then
		inactive_layers[li] = true
		refresh_inactive_flag()
	end
end

local voice_channel = {}
local function norm_midi_ch(ch)
	local n = tonumber(ch)
	if not n then
		return 1
	end
	n = math.floor(n)
	if n < 1 then
		return 1
	end
	if n > 16 then
		return ((n - 1) % 16) + 1
	end
	return n
end

local function host_midi_ch_inp()
	local ch_across = host_call("MidiChannel") or 0
	if ch_across < 0 then
		ch_across = 0
	end
	return (ch_across % 16) + 1, math.floor(ch_across / 16) + 1
end

local function record_voice_channel(id, ch)
	if id and id > 0 then
		voice_channel[id] = norm_midi_ch(ch)
	end
end

function playNote(note, velocity, duration, layer, channel, input, vol, pan, tune, slice, oscIndex)
	if type(note) == "table" then
		local t = note
		note, velocity, duration = t.note or t[1], t.velocity or t[2], t.duration or t[3]
		layer, channel, input = t.layer or t[4], t.channel or t[5], t.input or t[6]
		vol, pan, tune = t.vol or t[7], t.pan or t[8], t.tune or t[9]
		slice, oscIndex = t.slice or t[10], t.oscIndex or t[11]
	end
	if layer == nil then
		layer = _rt.scoped_layer()
	end
	duration = duration or -1
	local micros = duration > 0 and math.floor(duration * 1000) or (duration < 0 and -1 or 0)
	local offset_us = resolve_slice_offset_us(layer, oscIndex, slice)
	if offset_us == 0 and slice and slice >= 1 and Action.ZoneSliceStart then
		local z_us = host_call("ZoneSliceStart", 0, math.floor(slice) - 1)
		if z_us and z_us > 0 then
			offset_us = z_us
		end
	end
	local raw_ch = math.max(0, host_call_id(ACT_MIDI_CHANNEL) or 0)
	local id = host_call_id(ACT_PLAY_NOTE, note, velocity or 100, offset_us, micros)
	if id and id > 0 then
		local cur_ch, cur_inp = (raw_ch % 16) + 1, math.floor(raw_ch / 16) + 1
		local vch = cur_ch
		if channel ~= nil then
			local cn = math.floor(tonumber(channel) or cur_ch)
			vch = cn < 1 and 1 or (cn > 16 and (((cn - 1) % 16) + 1) or cn)
		end
		record_voice_channel(id, vch)
		if channel ~= nil or input ~= nil then
			local vinp = math.max(1, math.min(4, math.floor(tonumber(input) or cur_inp)))
			host_call_id(ACT.SetEventPar, id, 11, (vinp - 1) * 16 + (vch - 1))
		end
		local li = resolve_layer_index(layer)
		if li ~= nil then
			voice_layer[id] = li
		end
		if offset_us > 0 then
			host_call_id(ACT.SetEventPar, id, START_OFFSET, offset_us)
		end
	end
	if oscIndex and oscIndex >= 0 then
		host_call_id(ACT.SetEventPar, id, ZONE_SLOT, oscIndex)
	end
	if layer ~= nil and layer ~= -1 and layer ~= 0 then
		local li = resolve_layer_index(layer)
		host_call_id(ACT.SetEventParArr, id, ALLOW_GROUP, 0, ALL_GROUPS)
		if not (li ~= nil and inactive_layers[li]) then
			set_layer_groups(id, layer, 1)
		end
	else
		if _rt.scoped_layer() then
			-- An explicit 0 or -1 requests every layer, including our own.
			host_call_id(ACT.SetEventParArr, id, ALLOW_GROUP, 1, ALL_GROUPS)
		end
		if has_inactive_layers then
			for li in pairs(inactive_layers) do
				set_layer_groups(id, li, 0)
			end
		end
	end
	if vol and vol ~= 1 then
		changeVolume(id, vol, false, true)
	end
	if pan and pan ~= 0 then
		changePan(id, pan, false, true)
	end
	if tune and tune ~= 0 then
		changeTune(id, tune, false, true)
	end
	return id
end

local sustain_down = {}
local sustain_deferred = {}
local sustain_deferred_set = {}
for ch = 1, 16 do
	sustain_down[ch] = false
	sustain_deferred[ch] = {}
	sustain_deferred_set[ch] = {}
end

local function resolve_voice_ch(id, fallback_ch)
	local vch = voice_channel[id]
	if vch ~= nil then
		return vch
	end
	if fallback_ch ~= nil then
		return norm_midi_ch(fallback_ch)
	end
	local raw_ch = math.max(0, host_call("GetEventPar", id, 11) or 0)
	return (raw_ch % 16) + 1
end

local function flush_sustain_deferred(ch)
	local c = norm_midi_ch(ch)
	local list, active = sustain_deferred[c], sustain_deferred_set[c]
	local n = #list
	if n == 0 then
		return
	end
	for i = 1, n do
		local id = list[i]
		local was_active = active[id]
		active[id] = nil
		list[i] = nil
		voice_channel[id] = nil
		if was_active then
			host_call("NoteOff", id)
		end
	end
end

local function cancel_sustain_deferred(id)
	if not id then
		return
	end
	local vch = voice_channel[id]
	voice_channel[id] = nil
	if vch and sustain_deferred_set[vch] then
		sustain_deferred_set[vch][id] = nil
	else
		for c = 1, 16 do
			sustain_deferred_set[c][id] = nil
		end
	end
end

local function defer_sustain_note_off(ch, id)
	local c = norm_midi_ch(ch)
	local active = sustain_deferred_set[c]
	if id and id > 0 and not active[id] then
		active[id] = true
		voice_channel[id] = c
		table.insert(sustain_deferred[c], id)
	end
end

local function set_sustain(ch, down)
	local c = norm_midi_ch(ch)
	local next_down = down == true
	if sustain_down[c] == next_down then
		return
	end
	sustain_down[c] = next_down
	if not next_down then
		flush_sustain_deferred(c)
	end
end

function _rt.set_voice_gain(id, g)
	if type(id) ~= "number" or id <= 0 then
		return
	end
	local vg = _rt.voice_gain
	if g == nil then
		if vg[id] ~= nil then
			vg[id] = nil
			_rt.voice_gain_count = _rt.voice_gain_count - 1
		end
		return
	end
	if vg[id] == nil then
		if _rt.voice_gain_count >= 512 then
			table.clear(vg)
			_rt.voice_gain_count = 0
		end
		_rt.voice_gain_count = _rt.voice_gain_count + 1
	end
	vg[id] = g
end
function _rt.cancel_voice_fade(id)
	if id ~= nil then
		_rt.fade_gen[id] = nil
	end
end
function _rt.copy_into(dst, src)
	table.clear(dst)
	for k, v in pairs(src) do
		dst[k] = v
	end
	return dst
end

function __reset_runtime()
	for c = 1, 16 do
		sustain_down[c] = false
		table.clear(sustain_deferred[c])
		table.clear(sustain_deferred_set[c])
	end
	table.clear(voice_channel)
	table.clear(voice_layer)
	table.clear(_rt.fade_gen)
	table.clear(_rt.voice_gain)
	_rt.voice_gain_count = 0
	table.clear(waiting_release)
	table.clear(_rt.layer_inputs)
	table.clear(_rt.woke_from_release)
	_rt.beat_acc, _rt.beat_last_ms = 0, nil
	_rt.note_cb_epoch = 0
	_rt.note_time_base_ms = nil
	_rt.note_time_epoch = 0
	_rt.note_time_seq = 0
	hearing, posted = nil, nil
end

-- Explicit `releaseVoice(id)` (e.g. legato/mono voice replacement, arp step
-- release, controller cut) releases immediately even while CC64 sustain is
-- down. Only a `releaseVoice(id)` directly following `waitForRelease()` on
-- that coroutine (physical key-up lifecycle) defers until sustain lifts.
function releaseVoice(id)
	local co = coroutine.running()
	if co ~= nil and _rt.woke_from_release[co] and type(id) == "number" and id > 0 then
		local vch = resolve_voice_ch(id)
		if sustain_down[vch] then
			defer_sustain_note_off(vch, id)
			return
		end
	end
	voice_layer[id] = nil
	_rt.cancel_voice_fade(id)
	_rt.set_voice_gain(id, nil)
	cancel_sustain_deferred(id)
	host_call_id(ACT_NOTE_OFF, id)
end

-- A controller-type event's value, sent to the instrument `delta` ms on.
local function send(e, delta)
	local later = math.floor(math.max(0, delta or 0) * 1000)
	if e.type == Event.ControlChange then
		if e.channel ~= nil or e.input ~= nil then
			host_call_id(ACT.SetController, e.controller, e.value, later, e.channel or 1, e.input or 1)
		else
			host_call_id(ACT.SetController, e.controller, e.value, later)
		end
		local cc = e.controller
		if cc == 64 or cc == 121 or cc == 120 or cc == 123 then
			local ech = norm_midi_ch(e.channel or (host_midi_ch_inp()))
			if cc == 64 then
				local down = (tonumber(e.value) or 0) >= 64
				if later > 0 then
					spawn(function()
						wait(delta)
						set_sustain(ech, down)
					end)
				else
					set_sustain(ech, down)
				end
			elseif cc == 121 then
				if later > 0 then
					spawn(function()
						wait(delta)
						set_sustain(ech, false)
					end)
				else
					set_sustain(ech, false)
				end
			else
				if later > 0 then
					spawn(function()
						wait(delta)
						flush_sustain_deferred(ech)
					end)
				else
					flush_sustain_deferred(ech)
				end
			end
		end
	elseif e.type == Event.PitchBend then
		local pb = math.floor((e.bend or 0) * 8192 + 0.5)
		if e.channel ~= nil or e.input ~= nil then
			host_call_id(ACT.SetController, 128, pb, later, e.channel or 1, e.input or 1)
		else
			host_call_id(ACT.SetController, 128, pb, later)
		end
	elseif e.type == Event.AfterTouch then
		if e.channel ~= nil or e.input ~= nil then
			host_call_id(ACT.SetController, 129, e.value, later, e.channel or 1, e.input or 1)
		else
			host_call_id(ACT.SetController, 129, e.value, later)
		end
	elseif e.type == Event.PolyAfterTouch then
		if e.channel ~= nil or e.input ~= nil then
			host_call("SetPolyAt", e.note, e.value, later, e.channel or 1, e.input or 1)
		else
			host_call("SetPolyAt", e.note, e.value, later)
		end
	elseif e.type == Event.ProgramChange then
		local ch = math.max(0, math.min(63, math.floor((e.channel or 1) - 1)))
		if e.input ~= nil then
			host_call("SetMidi", ch, Event.ProgramChange, math.floor(e.program or e.value or 0), 0, e.input)
		else
			host_call("SetMidi", ch, Event.ProgramChange, math.floor(e.program or e.value or 0), 0)
		end
	end
end

-- Runs `handler` on the controller-type event `e` as it arrived: kept from
-- the instrument unless posted, replaced by the posted one if it changed.
local function hear(handler, e)
	if handler == nil then return end
	arrived, hearing, posted = _rt.copy_into(_rt.arrived, e), e, nil
	handler(e)
	if hearing == e then decide() end
end

decide = function()
	local out, delta = posted, posted_delta
	hearing, posted = nil, nil
	if out == nil then
		host_call_id(ACT_IGNORE_CONTROLLER)
		return
	end
	-- Posted later, or changed: the posted one stands in for it.
	if delta > 0 then
		host_call_id(ACT_IGNORE_CONTROLLER)
		return send(out, delta)
	end
	for k, v in pairs(out) do
		if arrived[k] ~= v then
			host_call_id(ACT_IGNORE_CONTROLLER)
			return send(out)
		end
	end
	if out.type == Event.ControlChange then
		local cc = out.controller
		if cc == 64 or cc == 121 or cc == 120 or cc == 123 then
			local och = norm_midi_ch(out.channel or (host_midi_ch_inp()))
			if cc == 64 then
				set_sustain(och, (tonumber(out.value) or 0) >= 64)
			elseif cc == 121 then
				set_sustain(och, false)
			else
				flush_sustain_deferred(och)
			end
		end
	end
end

local function post_note_event(e)
	if e.type == Event.NoteOn then
		-- Share playNote's layer defaults and explicit all-layer mask reset.
		return playNote(e.note, e.velocity, e.duration, e.layer, e.channel, e.input,
			e.vol, e.pan, e.tune, e.slice, e.oscIndex)
	elseif e.type == Event.NoteOff then
		local id = e.id
		if type(id) == "number" and id > 0 then
			local vch = resolve_voice_ch(id, e.channel)
			if sustain_down[vch] then
				defer_sustain_note_off(vch, id)
				return
			end
			voice_channel[id] = nil
		end
		_rt.cancel_voice_fade(id)
		_rt.set_voice_gain(id, nil)
		host_call_id(ACT_NOTE_OFF, id)
	end
end

function postEvent(e, delta)
	if e == hearing then
		posted, posted_delta = _rt.copy_into(_rt.posted, e), delta or 0
		return
	end
	-- Per-layer CC 120 (All Sound Off) panic scoping: only kill voices on `e.layer`.
	if e.type == Event.ControlChange and e.controller == 120 then
		local target_layer = resolve_layer_index(e.layer)
		if target_layer ~= nil then
			local function panic_layer()
				local doomed = {}
				for id, li in pairs(voice_layer) do
					if li == target_layer then
						table.insert(doomed, id)
					end
				end
				for _, id in ipairs(doomed) do
					voice_layer[id] = nil
					host_call("FadeOut", id, 0, 1)
				end
			end
			if delta and delta > 0 then
				spawn(function()
					wait(delta)
					panic_layer()
				end)
			else
				panic_layer()
			end
			return
		end
	end
	send(e, delta)
	if e.type == Event.NoteOn or e.type == Event.NoteOff then
		if delta and delta > 0 then
			local ev = table.copy(e)
			spawn(function()
				wait(delta)
				post_note_event(ev)
			end)
			return nil
		end
		return post_note_event(e)
	end
end

local function millidecibels(gain)
	return gain > 0 and math.floor(20000 * math.log10(gain)) or -100000
end

function changeVolume(id, gain, relative, immediate)
	if not relative then
		_rt.set_voice_gain(id, math.max(0, tonumber(gain) or 0))
	end
	if immediate ~= nil then
		host_call_id(ACT.ChangeVol, id, millidecibels(gain), relative and 1 or 0, immediate and 1 or 0)
	else
		host_call_id(ACT.ChangeVol, id, millidecibels(gain), relative and 1 or 0)
	end
end

function changeVolumedB(id, db, relative, immediate)
	if not relative then
		_rt.set_voice_gain(id, 10 ^ ((tonumber(db) or 0) / 20))
	end
	if immediate ~= nil then
		host_call_id(ACT.ChangeVol, id, math.floor(db * 1000), relative and 1 or 0, immediate and 1 or 0)
	else
		host_call_id(ACT.ChangeVol, id, math.floor(db * 1000), relative and 1 or 0)
	end
end

function changeTune(id, semitones, relative, immediate)
	if immediate ~= nil then
		host_call_id(ACT.ChangeTune, id, math.floor(semitones * 100000), relative and 1 or 0, immediate and 1 or 0)
	else
		host_call_id(ACT.ChangeTune, id, math.floor(semitones * 100000), relative and 1 or 0)
	end
end

function changePan(id, pan, relative, immediate)
	if immediate ~= nil then
		host_call_id(ACT.ChangePan, id, math.floor(pan * 1000), relative and 1 or 0, immediate and 1 or 0)
	else
		host_call_id(ACT.ChangePan, id, math.floor(pan * 1000), relative and 1 or 0)
	end
end

function changeNote(id, note)
	host_call_id(ACT.ChangeNote, id, math.floor(tonumber(note) or 0))
end

-- killVoice defaults to false (UVI's own prelude): the voice plays on silent.
-- Full UVI 4.0.9 signature: fadeout(voiceId, duration, killVoice, reset, layer).
local function fade_layer_matches(id, layer)
	local target = resolve_layer_index(layer)
	if target == nil then
		return true
	end
	local owner = voice_layer[id]
	return owner == nil or owner == target
end

function fadeout(id, ms, kill, reset, layer)
	if not fade_layer_matches(id, layer) then
		return
	end
	_rt.cancel_voice_fade(id)
	if reset then
		host_call_id(ACT.ChangeVol, id, 0, 0, 1)
	end
	host_call_id(ACT.FadeOut, id, math.floor((ms or 0) * 1000), kill and 1 or 0)
	if kill then
		voice_layer[id] = nil
		_rt.set_voice_gain(id, nil)
		cancel_sustain_deferred(id)
	else
		_rt.set_voice_gain(id, 0)
	end
end

function print(...)
	local parts = {}
	for i = 1, select("#", ...) do
		parts[i] = tostring((select(i, ...)))
	end
	host_call("Message", table.concat(parts, " "))
end

-- UVI's `_spawn` (its embedded `uvi.thread`): the task is queued, not run;
-- it starts at the end of the current instant, after the caller, with the
-- arguments it was given.
function spawn(f, ...)
	local args = table.pack(...)
	table.insert(__spawned, coroutine.create(function()
		return f(table.unpack(args, 1, args.n))
	end))
	if __mark_spawned then __mark_spawned() end
end

-- loadSample(oscillator, path, done): records at load time (`__record`); at
-- runtime dispatches off-audio-thread sample loading & atomic Plan swap via
-- the lock-free runtime channel and invokes `done(task)` once landed.
local loads
function loadSample(oscillator, path, done)
	if type(oscillator) == "userdata" then
		local g = _rt.sample_group(oscillator)
		if type(g) ~= "number" then return _rt.failed_task(done) end
		if loads then
			table.insert(loads, { g, oscillator.index - 1, path, oscillator.params.BaseNote })
		end
		local f = fields_of(oscillator)
		if f.params and type(path) == "string" then
			f.params.SamplePath = path
		end
		f.sampleInfo = nil
		f.slices = nil
		if not loads and runtime_connected() and type(path) == "string" then
			local p = f.params or EMPTY
			local slot = (f.index or 1) - 1
			f.loadingStatus = (f.loadingStatus or 0) + 1
			local id = __runtime_load_sample(
				g,
				slot,
				path,
				tonumber(p.BaseNote),
				tonumber(p.SampleStart),
				p.Reverse,
				tonumber(p.CoarseTune),
				tonumber(p.FineTune),
				tonumber(p.Gain)
			)
			if id and id > 0 then
				return register_swap(id, oscillator, "sample", done)
			end
			f.loadingStatus = math.max(0, (f.loadingStatus or 1) - 1)
			return _rt.failed_task(done)
		end
	end
	local task = make_task(AsyncTask, { success = true })
	if type(done) == "function" then
		done(task)
	end
	return task
end

-- loadImpulse(insert, path, done): the bank's response `path` (found by its
-- file name, as the program's own responses are listed) into the
-- convolution the engine plays for `insert`. It is decoded off the audio
-- thread and swapped in a few blocks later; the callback reports at once,
-- so a script that mutes while one loads (VWinds' room) unmutes.
function loadImpulse(insert, path, done)
	local fx = type(insert) == "userdata" and fields_of(insert).fx
	local ok = false
	if fx and type(path) == "string" then
		-- Before init the call waits in `pending`: it loads then.
		ok = host_call("LoadImpulse", fx[1], fx[2], fx[3], path) ~= nil or not __host
	end
	local task = make_task(AsyncTask, { success = ok })
	if type(done) == "function" then
		done(task)
	end
	return task
end

-- The program as it loads, run once off the audio thread: init and onLoad,
-- then what they spawned, every host call answered 0 and every wait
-- skipped. Returns the samples it loaded: {group, slot, path, base note}.
function __record()
	loads = {}
	__host = function()
		return 0
	end
	local runs = { coroutine.create(__entries[0]) }
	local i = 1
	while runs[i] and i <= 256 do
		local co, steps = runs[i], 0
		while coroutine.status(co) == "suspended" and steps < 1000 do
			coroutine.resume(co)
			steps = steps + 1
		end
		for _, spawned in ipairs(__spawned) do
			table.insert(runs, type(spawned) == "table" and spawned[1] or spawned)
		end
		table.clear(__spawned)
		i = i + 1
	end
	return loads
end

local function event(kind)
	if __note_info and __host == __native_host then
		local id, ch, inp, note, vel = __note_info(kind == Event.NoteOff)
		return {
			type = kind,
			id = id,
			note = note,
			velocity = vel,
			channel = ch,
			input = inp,
			layer = _rt.scoped_layer() or 0,
		}
	end
	local id = host_call("EventId")
	local ch, inp = host_midi_ch_inp()
	return {
		type = kind,
		id = id,
		note = host_call("EventNote"),
		-- A release reports its key-up velocity ($EVENT_PAR_REL_VELOCITY, 27).
		velocity = kind == Event.NoteOff and host_call("GetEventPar", id, 27) or host_call("EventVelocity"),
		channel = ch,
		input = inp,
		layer = _rt.scoped_layer() or 0,
	}
end

-- Whether init (and the saved state's onLoad) is running: it runs while
-- the engine is built, off the audio thread.
local initializing = false

-- A layer removes its groups from the shared input, so remember the
-- original recipients for key-up even after the group mask has changed.
_rt.layer_inputs = {}

-- Entries by the engine's callback number: init, note, release, controller.
__entries = {
	[0] = function()
		-- UVI calls onTransport when the host starts and stops.
		if onTransport then
			host_call("SetListener", 1, 1)
			host_call("SetListener", 2, 1)
		end
		for _, call in ipairs(pending) do
			__host(table.unpack(call, 1, call.n))
		end
		pending = {}
		for route, amount in pairs(pending_routes) do
			__host(Action.RouteAmount, route, amount)
		end
		pending_routes = {}
		apply_levels()
		for _, m in ipairs(macros) do
			send_macro(m)
		end
		initializing = true
		local ok, err = pcall(function()
			if onInit then
				onInit()
			end
			-- The state the program saved (`onSave`) comes back after init.
			local found, state = pcall(require, "__state")
			if onLoad and found and state ~= true then
				onLoad(state)
			end
		end)
		initializing = false
		if not ok then
			error(err, 0)
		end
	end,
	[1] = function()
		if stale then
			apply_levels()
		end
		_rt.note_cb_epoch = _rt.note_cb_epoch + 1
		local e = event(Event.NoteOn)
		if e.layer == 0 then
			host_call_id(ACT_IGNORE_EVENT, e.id)
		else
			-- Leave the original event alive for the other layers.
			if not set_layer_groups(e.id, e.layer, 0, true) then return end
			_rt.layer_inputs[e.id] = true
		end
		local handler = onNote or onEvent
		if handler then
			handler(e)
		end
	end,
	[2] = function()
		_rt.note_cb_epoch = _rt.note_cb_epoch + 1
		local e = event(Event.NoteOff)
		local handler = onRelease or onEvent
		local waiters = waiting_release[e.id]
		if e.layer ~= 0 then
			if onNote or onEvent then
				if not _rt.layer_inputs[e.id] then return end
				_rt.layer_inputs[e.id] = nil
			elseif not set_layer_groups(e.id, e.layer, nil, true) then
				return
			end
		elseif handler then
			host_call_id(ACT_IGNORE_EVENT, e.id)
		end
		if waiters then
			waiting_release[e.id] = nil
			for _, cb in ipairs(waiters) do
				host_call_id(ACT_STOP_WAIT, cb, 0)
			end
		end
		voice_layer[e.id] = nil
		if type(onNoteDepressed) == "function" then
			onNoteDepressed(e, e.id)
		end
		if handler then
			handler(e)
		end
		if not (sustain_deferred_set[e.channel] and sustain_deferred_set[e.channel][e.id]) then
			voice_channel[e.id] = nil
		end
	end,
	-- The editor moved widget `__widget` (its place in `__ui.widgets`) to
	-- `__widget_value`: its `changed` runs, as a click would. A button's
	-- value stays a boolean (0 is true in Lua), a menu's an index.
	[4] = function()
		local w, v = __ui.widgets[__widget], __widget_value
		if w == nil then
			__widget_mods = nil
			return
		end
		if ((w.kind == "Label" and rawget(w, "editable") == true) or w.kind == "FileSelector" or w.kind == "TextEditor") and type(__widget_text) == "string" then
			rawset(w, "text", __widget_text)
			if w.kind == "FileSelector" then
				rawset(w, "__text", __widget_text)
				rawset(w, "selectedFile", __widget_text)
			end
			__widget_text = nil
			if type(rawget(w, "changed")) == "function" then
				w:changed()
			end
			__widget_mods = nil
			return
		end
		if rawget(w, "setValue") == nil then
			__widget_mods = nil
			return
		end
		if w.kind == "Table" or w.kind == "StepModulation" or w.kind == "XY" then
			-- A table, step modulator, or XY pad moves one cell/axis; a move that names none changes nothing.
			local index = __widget_cell
			if index == nil then
				__widget_mods = nil
				return
			end
			if w.kind ~= "XY" and w.integer then v = math.floor(v + 0.5) end
			-- `w:setValue(index, v)` already invokes `run_changed(w, index)` once.
			w:setValue(index, v)
			__widget_mods = nil
			return
		end
		if type(w.value) == "boolean" then
			v = v ~= 0
		elseif w.kind == "Menu" or w.kind == "ParamMenu" or rawget(w, "integer") == true then
			v = math.floor(v + 0.5)
		end
		w:setValue(v, __FORCE)
		__widget_mods = nil
	end,
	-- Polyphonic aftertouch on key `PolyAtNum`, or a note's own pressure.
	[6] = function()
		local note = host_call("PolyAtNum")
		local ch, inp = host_midi_ch_inp()
		hear(onPolyAfterTouch or onEvent, {
			type = Event.PolyAfterTouch,
			note = note,
			value = host_call("PolyAt", note),
			channel = ch,
			input = inp,
		})
	end,
	-- The host started (signal 1) or stopped its transport.
	[5] = function()
		onTransport(host_call("SignalType") == 1)
	end,
	[3] = function()
		if __cc_info and __host == __native_host then
			local h_cc = onController or onEvent
			local h_pb = onPitchBend or onEvent
			local h_at = onAfterTouch or onEvent
			local h_pc = onProgramChange or onEvent
			local cc, ch, inp, val, filtered = __cc_info(h_cc ~= nil, h_pb ~= nil, h_at ~= nil, h_pc ~= nil)
			if filtered then
				return
			end
			if cc == 128 then
				if h_pb then
					hear(h_pb, { type = Event.PitchBend, bend = val / 8192, channel = ch, input = inp })
				end
			elseif cc == 129 then
				if h_at then
					hear(h_at, { type = Event.AfterTouch, value = val, channel = ch, input = inp })
				end
			elseif cc == 130 then
				if h_pc then
					local prog = val or 0
					hear(h_pc, { type = Event.ProgramChange, program = prog, value = prog, channel = ch, input = inp })
				end
			elseif not h_cc then
				if cc == 64 then
					set_sustain(ch, (val or 0) >= 64)
				elseif cc == 121 then
					set_sustain(ch, false)
				elseif cc == 120 or cc == 123 then
					flush_sustain_deferred(ch)
				end
			else
				hear(h_cc, { type = Event.ControlChange, controller = cc, value = val, channel = ch, input = inp })
			end
			return
		end
		local cc = host_call("CcNum")
		local ch, inp = host_midi_ch_inp()
		-- Pitch bend, channel pressure, and virtual program change come as controllers 128..130.
		if cc == 128 then
			local h = onPitchBend or onEvent
			if h then
				hear(h, { type = Event.PitchBend, bend = host_call("Cc", 128) / 8192, channel = ch, input = inp })
			end
		elseif cc == 129 then
			local h = onAfterTouch or onEvent
			if h then
				hear(h, { type = Event.AfterTouch, value = host_call("Cc", 129), channel = ch, input = inp })
			end
		elseif cc == 130 then
			local h = onProgramChange or onEvent
			if h then
				local prog = host_call("Cc", 130) or 0
				hear(h, { type = Event.ProgramChange, program = prog, value = prog, channel = ch, input = inp })
			end
		else
			if (cc == 6 or cc == 38) and not __midi_flags.data_entry_as_cc then
				return
			end
			if (cc == 98 or cc == 99) and not __midi_flags.nrpn_as_cc then
				return
			end
			if (cc == 100 or cc == 101) and not __midi_flags.rpn_as_cc then
				return
			end
			local h = onController or onEvent
			if not h then
				if cc == 64 then
					set_sustain(ch, (host_call("Cc", 64) or 0) >= 64)
				elseif cc == 121 then
					set_sustain(ch, false)
				elseif cc == 120 or cc == 123 then
					flush_sustain_deferred(ch)
				end
				return
			end
			hear(h, { type = Event.ControlChange, controller = cc, value = host_call("Cc", cc), channel = ch, input = inp })
		end
	end,
	-- Engine `midi_in` (entry 7): dispatches 0xC0 Program Change to `onProgramChange` / `onEvent`.
	[7] = function()
		local cmd = host_call("GetEventPar", 0, 12)
		if cmd == Event.ProgramChange then
			local ch_across = host_call("GetEventPar", 0, 11) or 0
			local prog = host_call("GetEventPar", 0, 13) or 0
			local inp = math.floor(ch_across / 16) + 1
			local ch = (ch_across % 16) + 1
			hear(onProgramChange or onEvent, {
				type = Event.ProgramChange,
				program = prog,
				value = prog,
				channel = ch,
				input = inp,
			})
		end
	end,
	-- Rack installed this program into a slot (entry 8): invokes `onLoadIntoSlot(slotIndex)`.
	[8] = function()
		if type(onLoadIntoSlot) == "function" then
			onLoadIntoSlot(__load_into_slot or 1)
		end
	end,
}

-- Builtins the engine answers with what it has; files, state and key colours
-- belong to the editor and are inert here.
function table.copy(t)
	local out = {}
	for k, v in pairs(t) do
		out[k] = type(v) == "table" and table.copy(v) or v
	end
	return out
end

function controlChange(cc, value, channel, input)
	if channel ~= nil or input ~= nil then
		host_call("SetController", cc, value, 0, channel or 1, input or 1)
	else
		host_call("SetController", cc, value)
	end
	if cc == 64 or cc == 121 or cc == 120 or cc == 123 then
		local ech = norm_midi_ch(channel or (host_midi_ch_inp()))
		if cc == 64 then
			set_sustain(ech, (tonumber(value) or 0) >= 64)
		elseif cc == 121 then
			set_sustain(ech, false)
		else
			flush_sustain_deferred(ech)
		end
	end
end

function pitchBend(value, channel, input)
	local scaled = math.floor((value or 0) * 8192 + 0.5)
	if channel ~= nil or input ~= nil then
		host_call("SetController", 128, scaled, 0, channel or 1, input or 1)
	else
		host_call("SetController", 128, scaled)
	end
end

function afterTouch(value, channel, input)
	local v = math.floor(tonumber(value) or 0)
	if channel ~= nil or input ~= nil then
		host_call("SetController", 129, v, 0, channel or 1, input or 1)
	else
		host_call("SetController", 129, v)
	end
end

-- UVI 4.0.9 signature: polyAfterTouch(value, note, channel, input).
function polyAfterTouch(value, note, channel, input)
	local v = math.floor(tonumber(value) or 0)
	local k = math.floor(tonumber(note) or 0)
	if channel ~= nil or input ~= nil then
		host_call("SetPolyAt", k, v, 0, channel or 1, input or 1)
	else
		host_call("SetPolyAt", k, v)
	end
end

function programChange(program, channel, input)
	local ch = math.max(0, math.min(63, math.floor((tonumber(channel) or 1) - 1)))
	local prog = math.floor(tonumber(program) or 0)
	if input ~= nil then
		host_call("SetMidi", ch, Event.ProgramChange, prog, 0, input)
	else
		host_call("SetMidi", ch, Event.ProgramChange, prog, 0)
	end
end

__midi_flags = { data_entry_as_cc = false, nrpn_as_cc = false, rpn_as_cc = false }
function enable_data_entry_as_cc(enable)
	local v = enable ~= false
	__midi_flags.data_entry_as_cc = v
	if __set_midi_flag then __set_midi_flag(0, v) end
end
function enable_nrpn_as_cc(enable)
	local v = enable ~= false
	__midi_flags.nrpn_as_cc = v
	if __set_midi_flag then __set_midi_flag(1, v) end
end
function enable_rpn_as_cc(enable)
	local v = enable ~= false
	__midi_flags.rpn_as_cc = v
	if __set_midi_flag then __set_midi_flag(2, v) end
end

-- MidiEvent & MidiSequence (UVI Falcon MIDI file API).
MidiEvent = {}
MidiEvent.__index = MidiEvent
function MidiEvent.MidiEvent(ev, beat, track)
	local out
	if type(ev) == "table" then
		out = table.copy(ev)
		out.beat = beat ~= nil and beat or (out.beat or 0)
		out.track = track ~= nil and track or (out.track or 1)
	else
		out = { type = ev or Event.NoteOn, note = 60, velocity = 100, channel = 1, beat = beat or 0, track = track or 1, duration = 0 }
	end
	return setmetatable(out, MidiEvent)
end
setmetatable(MidiEvent, {
	__call = function(_, ...)
		return MidiEvent.MidiEvent(...)
	end,
})

function postMidiEvent(ev, delta)
	if type(ev) ~= "table" then
		return
	end
	return postEvent(ev, delta)
end

MidiSequence = {}
MidiSequence.__index = MidiSequence
setmetatable(MidiSequence, {
	__call = function(_)
		return setmetatable({ tracks = {} }, MidiSequence)
	end,
})

local function seq_track(seq, track)
	local idx = math.max(1, math.floor(tonumber(track) or 1))
	local list = seq.tracks[idx]
	if not list then
		list = {}
		seq.tracks[idx] = list
	end
	return list
end

function MidiSequence:insertEvent(ev, beat, track)
	local item = MidiEvent(ev, beat, track)
	local list = seq_track(self, item.track)
	local pos = #list + 1
	for i = 1, #list do
		if (list[i].beat or 0) > (item.beat or 0) then
			pos = i
			break
		end
	end
	table.insert(list, pos, item)
	return pos
end

function MidiSequence:getNumEventsForTrack(track)
	local list = self.tracks[math.max(1, math.floor(tonumber(track) or 1))]
	return list and #list or 0
end

function MidiSequence:getEvent(index, track)
	local list = self.tracks[math.max(1, math.floor(tonumber(track) or 1))]
	return list and list[math.floor(tonumber(index) or 0)] or nil
end

function MidiSequence:findAt(beat, track)
	local list = self.tracks[math.max(1, math.floor(tonumber(track) or 1))]
	if not list then return nil end
	local b = tonumber(beat) or 0
	for i, ev in ipairs(list) do
		if math.abs((ev.beat or 0) - b) <= 1e-6 then
			return i
		end
	end
	return nil
end

function MidiSequence:findNextAt(beat, track)
	local list = self.tracks[math.max(1, math.floor(tonumber(track) or 1))]
	if not list then return nil end
	local b = tonumber(beat) or 0
	for i, ev in ipairs(list) do
		if (ev.beat or 0) >= b - 1e-6 then
			return i
		end
	end
	return nil
end

function MidiSequence:findPreviousAt(beat, track)
	local list = self.tracks[math.max(1, math.floor(tonumber(track) or 1))]
	if not list then return nil end
	local b = tonumber(beat) or 0
	local best = nil
	for i, ev in ipairs(list) do
		if (ev.beat or 0) <= b + 1e-6 then
			best = i
		else
			break
		end
	end
	return best
end

-- Element class parameter constant tables.
Keygroup = {
	Parameters = {
		Gain = "Gain", Pan = "Pan", Mute = "Mute", Bypass = "Bypass",
		LowKey = "LowKey", HighKey = "HighKey", LowVelocity = "LowVelocity", HighVelocity = "HighVelocity",
		Tune = "Tune", ExclusiveGroup = "ExclusiveGroup", TriggerRule = "TriggerRule", TriggerMode = "TriggerMode",
	},
}
Oscillator = {
	Parameters = {
		Gain = "Gain", Pitch = "Pitch", CoarseTune = "CoarseTune", FineTune = "FineTune",
		NoteTracking = "NoteTracking", Bypass = "Bypass", BaseNote = "BaseNote",
	},
}
function Oscillator:getSliceInfo()
	return Element.getSliceInfo(self)
end

SampleBasedOscillator = {
	Parameters = {
		SamplePath = "SamplePath", BaseNote = "BaseNote", CoarseTune = "CoarseTune", FineTune = "FineTune",
		Gain = "Gain", Reverse = "Reverse", SampleStart = "SampleStart", StartOffset = "StartOffset",
		LoopStart = "LoopStart", LoopEnd = "LoopEnd",
	},
}
function SampleBasedOscillator:getSliceInfo()
	return Element.getSliceInfo(self)
end

SampleMappingOscillator = {
	Parameters = {
		SamplePath = "SamplePath", Gain = "Gain", Pitch = "Pitch", Bypass = "Bypass", SampleStart = "SampleStart",
	},
}
function SampleMappingOscillator:getSliceInfo()
	return Element.getSliceInfo(self)
end
function SampleMappingOscillator:getLoadingStatus()
	return Element.getLoadingStatus(self)
end
function SampleMappingOscillator:getNumZones()
	return Element.getNumZones(self)
end
function SampleMappingOscillator:loadMapping(path, done)
	return Element.loadMapping(self, path, done)
end
function SampleMappingOscillator:purgeZones(zones)
	return Element.purgeZones(self, zones)
end
function SampleMappingOscillator:unpurgeZones(zones)
	return Element.unpurgeZones(self, zones)
end
function SampleMappingOscillator:waitForLoading()
	return Element.waitForLoading(self)
end

SamplePlayer = {
	Parameters = {
		SamplePath = "SamplePath", BaseNote = "BaseNote", CoarseTune = "CoarseTune", FineTune = "FineTune",
		Gain = "Gain", Reverse = "Reverse", NoteTracking = "NoteTracking", Bypass = "Bypass", SampleStart = "SampleStart",
	},
}
function SamplePlayer:getSliceInfo()
	return Element.getSliceInfo(self)
end
SampledReverb = {
	loadImpulse = loadImpulse,
}

-- Full UVI 4.0.9 signature: fadein(voiceId, duration, reset, layer).
function fadein(id, ms, reset, layer)
	if not fade_layer_matches(id, layer) then
		return
	end
	_rt.cancel_voice_fade(id)
	if reset then
		host_call_id(ACT.ChangeVol, id, 0, 0, 1)
	end
	host_call_id(ACT.FadeIn, id, math.floor((ms or 0) * 1000))
	_rt.set_voice_gain(id, 1)
end

-- Native sample-accurate fades for endpoints (0 / 1 from silence) and a bounded
-- generational coroutine ramp for intermediate targets (`0 < to < 1`, `dur > 0`).
local function fade_mdb(g)
	if g <= 0 then
		return -100000
	end
	return math.floor(20000 * math.log10(g) + 0.5)
end

local function start_fade(id, from, to, ms, reset, layer)
	if not fade_layer_matches(id, layer) then
		return
	end
	local target = math.max(0, math.min(1, tonumber(to) or 0))
	local start = from ~= nil and math.max(0, math.min(1, tonumber(from) or 0)) or nil
	local dur = math.max(0, tonumber(ms) or 0)
	local micros = math.floor(dur * 1000)
	if reset then
		host_call_id(ACT.ChangeVol, id, 0, 0, 1)
		_rt.set_voice_gain(id, 1)
	end
	if target <= 0 then
		_rt.cancel_voice_fade(id)
		if start ~= nil and start > 0 and start < 1 then
			host_call_id(ACT.ChangeVol, id, fade_mdb(start), 0, 1)
		end
		host_call_id(ACT.FadeOut, id, micros, 0)
		_rt.set_voice_gain(id, 0)
		return
	end
	if target >= 1 and (start == nil or start <= 0) then
		_rt.cancel_voice_fade(id)
		host_call_id(ACT.FadeIn, id, micros)
		_rt.set_voice_gain(id, 1)
		return
	end
	local target_mdb = fade_mdb(target)
	if dur <= 0 then
		_rt.cancel_voice_fade(id)
		host_call_id(ACT.ChangeVol, id, target_mdb, 0, 1)
		_rt.set_voice_gain(id, target)
		return
	end
	-- Ramping up from silence to an intermediate target uses native FadeIn.
	if start ~= nil and start <= 0 then
		_rt.cancel_voice_fade(id)
		host_call_id(ACT.ChangeVol, id, target_mdb, 0, 1)
		host_call_id(ACT.FadeIn, id, micros)
		_rt.set_voice_gain(id, target)
		return
	end
	-- Intermediate ramp (`0 < target < 1`, or `target == 1` from `0 < start < 1`):
	-- step smoothly over `dur` ms via a bounded coroutine ramp cancelled on newer fades/release.
	local start_val = start ~= nil and start or (_rt.voice_gain[id] or 1)
	if math.abs(target - start_val) < 1e-6 then
		_rt.cancel_voice_fade(id)
		host_call_id(ACT.ChangeVol, id, target_mdb, 0, 1)
		_rt.set_voice_gain(id, target)
		return
	end
	if start ~= nil then
		host_call_id(ACT.ChangeVol, id, fade_mdb(start_val), 0, 1)
		_rt.set_voice_gain(id, start_val)
	end
	local gen = (_rt.fade_gen[id] or 0) + 1
	_rt.fade_gen[id] = gen
	local steps = dur >= 6 and math.max(2, math.min(32, math.ceil(dur / 5))) or 1
	local step_ms = dur / steps
	spawn(function()
		for step = 1, steps do
			wait(step_ms)
			if _rt.fade_gen[id] ~= gen then
				return
			end
			local frac = step / steps
			local g = step == steps and target or (start_val + (target - start_val) * frac)
			host_call_id(ACT.ChangeVol, id, fade_mdb(g), 0, 0)
			_rt.set_voice_gain(id, g)
		end
		if _rt.fade_gen[id] == gen then
			_rt.fade_gen[id] = nil
		end
	end)
end

-- UVI 4.0.9 signature: fade(voiceId, targetValue, duration, layer)
-- (also accepts optional reset before layer if 5 args are supplied).
function fade(id, to, ms, a4, a5)
	if a5 ~= nil then
		start_fade(id, nil, to, ms, a4, a5)
	else
		start_fade(id, nil, to, ms, false, a4)
	end
end

-- UVI 4.0.9 signature: fade2(voiceId, startValue, targetValue, duration, layer)
function fade2(id, from, to, ms, layer)
	start_fade(id, from, to, ms, false, layer)
end

-- class 'Name' or class 'Name' (Base): luabind-style classes. Calling the
-- class makes an instance and runs its __init.
local function construct(cls, ...)
	local object = setmetatable({}, cls)
	if cls.__init then
		cls.__init(object, ...)
	end
	return object
end

function class(name)
	local cls = {}
	cls.__index = cls
	setmetatable(cls, { __call = construct })
	_G[name] = cls
	return function(base)
		setmetatable(cls, { __index = base, __call = construct })
	end
end

-- uvi.ChordRec: names the chord of sorted notes by pitch-class templates.
-- Returns root, kind ("" major, "m" minor, ...) and bass pitch classes.
ChordRec = {}
local CHORDS = {
	{ "", { 0, 4, 7 } }, { "m", { 0, 3, 7 } }, { "7", { 0, 4, 7, 10 } },
	{ "maj7", { 0, 4, 7, 11 } }, { "m7", { 0, 3, 7, 10 } }, { "dim", { 0, 3, 6 } },
	{ "aug", { 0, 4, 8 } }, { "sus4", { 0, 5, 7 } }, { "sus2", { 0, 2, 7 } },
	{ "5", { 0, 7 } },
}
function ChordRec.chordKind(notes)
	local classes = {}
	for _, note in ipairs(notes) do
		classes[note % 12] = true
	end
	local count = 0
	for _ in pairs(classes) do
		count = count + 1
	end
	for _, chord in ipairs(CHORDS) do
		local kind, intervals = chord[1], chord[2]
		if #intervals == count then
			for root in pairs(classes) do
				local all = true
				for _, interval in ipairs(intervals) do
					all = all and classes[(root + interval) % 12] == true
				end
				if all then
					return root, kind, notes[1] % 12
				end
			end
		end
	end
end

-- uvi.AsyncUpdater: coalescing asynchronous callback trigger (used by
-- ProbabilityArp / OstinatoArp chord recognition).
AsyncUpdater = {}
AsyncUpdater.__index = AsyncUpdater
setmetatable(AsyncUpdater, {
	__call = function(_, callback)
		return setmetatable({ callback = callback, _gen = 0, _pending = false }, AsyncUpdater)
	end,
})
function AsyncUpdater.new(callback)
	return AsyncUpdater(callback)
end
function AsyncUpdater:trigger(delayMs)
	self._gen = self._gen + 1
	local gen = self._gen
	self._pending = true
	local ms = tonumber(delayMs) or 0
	spawn(function()
		if ms > 0 then
			wait(ms)
		end
		if self._gen == gen and self._pending then
			self._pending = false
			if type(self.callback) == "function" then
				self.callback()
			end
		end
	end)
end
AsyncUpdater.triggerAsyncUpdate = AsyncUpdater.trigger
function AsyncUpdater:cancel()
	self._gen = self._gen + 1
	self._pending = false
end
AsyncUpdater.cancelPendingUpdate = AsyncUpdater.cancel
function AsyncUpdater:isUpdatePending()
	return self._pending
end

-- UVI's `_run`: the task runs at once, depth first, and the caller goes
-- on when it ends or first waits; the rest runs after that wait.
-- Pre-registers a distinct `CoId` / `CallbackId` before `coroutine.resume`
-- so `waitForRelease()` inside `f` never inherits the parent's `CallbackId`.
function run(f, ...)
	local co = coroutine.create(f)
	local slot_idx, slot_gen, prev_cb, cp_before
	if __begin_run then
		slot_idx, slot_gen, prev_cb, cp_before = __begin_run(co)
		if slot_idx == false then
			return
		end
	end
	local ok, waited = coroutine.resume(co, ...)
	local suspended = ok and coroutine.status(co) == "suspended"
	local child_sliced = false
	if slot_idx ~= nil and __end_run then
		child_sliced = __end_run(slot_idx, slot_gen, prev_cb, cp_before or 0, suspended, ok) == true
	end
	if not ok then
		error(waited, 0)
	elseif suspended then
		if slot_idx ~= nil then
			local wait_arg = (not child_sliced) and (waited or 0) or false
			table.insert(__spawned, { slot_idx, wait_arg, slot_gen })
		else
			table.insert(__spawned, { co, waited or 0 })
		end
		if __mark_spawned then __mark_spawned() end
	end
end

runSync = run
runAsync = spawn

-- A path a script names, relative to its own folder in the bank (`__dir`),
-- as the bank path its data file is carried under.
local function bank_path(path)
	local found, dir = pcall(require, "__dir")
	local full = (found and type(dir) == "string" and dir .. "/" or "") .. tostring(path):gsub("\\", "/")
	local parts = {}
	for part in string.gmatch(full, "[^/]+") do
		if part == ".." then
			table.remove(parts)
		elseif part ~= "." then
			table.insert(parts, part)
		end
	end
	return table.concat(parts, "/")
end

do
	local found, dir = pcall(require, "__dir")
	if found and type(dir) == "string" and dir ~= "" then
		__ui.script_dir = dir
	end
end

-- Script presets saved this session (saveState/saveData), by bank path.
-- Each also goes out to the host (`__take_file`, read with the project's
-- state), which writes it under KONTRA's saves for this instrument; the
-- next load carries those files back as the bank's own.
local stored = {}
local outbox = {}

local function keep(path, file)
	local key = bank_path(path)
	stored[key] = file
	table.insert(outbox, key)
end

-- The oldest saved file the host has not written yet: its bank path and
-- its table; nothing once all are out.
function __take_file()
	local key = table.remove(outbox, 1)
	if key ~= nil then
		return key, stored[key]
	end
end

-- loadData(path, done): the JSON file's table. The program carries the
-- bank's data files (the format reader), so this reads no disk; a file it
-- does not carry calls nothing, as a failed load does.
function loadData(path, done)
	local file = stored[bank_path(path)] or __file(bank_path(path))
	local ok = file ~= nil and file.data ~= nil
	local task = make_task(AsyncDataLoadTask, { success = ok, data = ok and file.data or nil })
	if ok and type(done) == "function" then
		done(file.data, task)
	end
	return task
end

function loadTextData(path, done)
	local key = bank_path(path)
	local file = stored[key] or __file(key)
	local text = file and (file.text ~= nil and file.text or (type(file.data) == "string" and file.data or nil)) or nil
	local task = make_task(AsyncDataLoadTask, { success = text ~= nil, data = text })
	if text ~= nil and type(done) == "function" then
		done(text, task)
	end
	return task
end

function saveTextData(text, path, done)
	keep(path, { text = tostring(text or "") })
	local task = make_task(AsyncDataSaveTask, { success = true })
	if type(done) == "function" then
		done(task)
	end
	return task
end

-- UVI 4.0.9 signature: createMidiFile(maxNumTracks, maxNumEvents, callback).
function createMidiFile(maxNumTracks, maxNumEvents, callback)
	if type(maxNumTracks) == "function" then
		callback, maxNumTracks, maxNumEvents = maxNumTracks, nil, nil
	elseif type(maxNumEvents) == "function" then
		callback, maxNumEvents = maxNumEvents, nil
	end
	local seq = MidiSequence()
	seq.maxNumTracks = tonumber(maxNumTracks)
	seq.maxNumEvents = tonumber(maxNumEvents)
	if type(callback) == "function" then
		local task = make_task(AsyncMidiFileLoadTask, { success = true, midi = seq })
		callback(task)
		return task
	end
	return seq
end

function saveMidi(seq, path, done)
	keep(path, { midi = seq })
	local task = make_task(AsyncDataSaveTask, { success = true })
	if type(done) == "function" then
		done(task)
	end
	return task
end

function loadMidi(path, done)
	local key = bank_path(path)
	local file = stored[key] or __file(key)
	local seq = file and file.midi or nil
	local task = make_task(AsyncMidiFileLoadTask, { success = seq ~= nil, midi = seq })
	if seq ~= nil and type(done) == "function" then
		done(task)
	end
	return task
end

local function glob_matches(path, filter)
	if type(filter) ~= "string" or filter == "" or filter == "*" or filter == "*.*" then
		return true
	end
	local lower = string.lower(path)
	for pat in string.gmatch(filter, "[^;,%s]+") do
		local lua_pat = "^" .. string.gsub(string.lower(pat), "([%.%+%-%^%$%(%)%[%]%%])", "%%%1")
		lua_pat = string.gsub(lua_pat, "%*", ".*") .. "$"
		local name = string.match(lower, "[^/]+$") or lower
		if string.match(name, lua_pat) then
			return true
		end
	end
	return false
end

function listFiles(path, filter, done)
	if type(filter) == "function" and done == nil then
		done, filter = filter, nil
	end
	local prefix = bank_path(path or "")
	local seen, result = {}, {}
	local function add(p)
		local lp = string.lower(p)
		if not seen[lp] and glob_matches(p, filter) then
			seen[lp] = true
			table.insert(result, p)
		end
	end
	if __list_files then
		for _, p in ipairs(__list_files(prefix)) do
			add(p)
		end
	end
	local pref_low = string.lower(prefix)
	for k in pairs(stored) do
		local kl = string.lower(k)
		if pref_low == "" or kl == pref_low or (string.sub(kl, 1, #pref_low) == pref_low and string.sub(kl, #pref_low + 1, #pref_low + 1) == "/") then
			add(k)
		end
	end
	table.sort(result)
	local task = make_task(AsyncListFilesTask, { success = true, result = result })
	if type(done) == "function" then
		done(task)
	end
	return task
end

local function walk_purge(el, purged)
	if type(el) ~= "userdata" then
		return
	end
	local fields = fields_of(el)
	purge_groups(fields, purged and 0 or 1)
	for _, key in raw_ipairs(containers) do
		for _, child in raw_ipairs(container_list(fields, key)) do
			walk_purge(child, purged)
		end
	end
end

function purge(target, done)
	if type(target) == "function" and done == nil then
		done, target = target, Program
	end
	walk_purge(target or Program, true)
	local task = make_task(AsyncTask, { success = true })
	if type(done) == "function" then
		done(task)
	end
	return task
end

function unpurge(target, done)
	if type(target) == "function" and done == nil then
		done, target = target, Program
	end
	walk_purge(target or Program, false)
	local task = make_task(AsyncTask, { success = true })
	if type(done) == "function" then
		done(task)
	end
	return task
end

-- UVI 4.0.9 signature: setPlaybackOptions(oscillator, start, end_, loopType, loopStart, loopEnd, playForward, callback)
-- Also supports backwards-compatible table form: setPlaybackOptions(oscillator, options_table, done).
function setPlaybackOptions(oscillator, start, end_, loopType, loopStart, loopEnd, playForward, callback)
	local options, done
	if type(start) == "table" then
		options = start
		done = end_
	else
		options = {}
		if start ~= nil then options.SampleStart = start end
		if end_ ~= nil then options.SampleEnd = end_ end
		if loopType ~= nil then options.LoopMode = loopType end
		if loopStart ~= nil then options.LoopStart = loopStart end
		if loopEnd ~= nil then options.LoopEnd = loopEnd end
		if playForward ~= nil then
			local forward = playForward == true or (type(playForward) == "number" and playForward ~= 0)
			options.Reverse = not forward
		end
		done = callback
	end
	if type(oscillator) == "userdata" and type(options) == "table" then
		local g = _rt.sample_group(oscillator)
		if type(g) ~= "number" then return _rt.failed_task(done) end
		local f = fields_of(oscillator)
		local p = f.params
		if p then
			for k, v in pairs(options) do
				p[k] = v
			end
		end
		if runtime_connected() then
			local slot = (f.index or 1) - 1
			local s_start = tonumber(options.SampleStart or options.StartOffset or options.start)
			local l_start = tonumber(options.LoopStart or options.loopStart)
			local l_end = tonumber(options.LoopEnd or options.loopEnd)
			local l_mode = tonumber(options.LoopMode or options.loopMode)
			local reverse = options.Reverse
			if reverse == nil then
				reverse = options.reverse
			end
			f.loadingStatus = (f.loadingStatus or 0) + 1
			local id = __runtime_playback_opts(g, slot, s_start, l_start, l_end, l_mode, reverse)
			if id and id > 0 then
				return register_swap(id, oscillator, "playback", done)
			end
			f.loadingStatus = math.max(0, (f.loadingStatus or 1) - 1)
			return _rt.failed_task(done)
		end
	end
	local task = make_task(AsyncTask, { success = type(oscillator) == "userdata" })
	if type(done) == "function" then
		done(task)
	end
	return task
end

-- loadState(path, done): a saved script preset. Its widgets take their
-- values and run `changed` as on a reload, then `onLoad` gets its state.
-- Milliseconds of audio between the controls a loaded preset sets: longer
-- than a 512-frame block at 48 kHz.
local PRESET_PACE = 12

-- Sets `file`'s values on the widgets, `pace(PRESET_PACE)` after each
-- control with a changed, then hands its state to onLoad and calls `done`.
local function land(file, done, pace, task)
	for _, w in ipairs(__ui.widgets) do
		if task and task.cancelled then
			return
		end
		local text = w.name and file.values[w.name]
		local ok, err = true, nil
		if text ~= nil and w.kind == "Table" and w.persistent ~= false then
			for i, v in ipairs(cells(text)) do
				w:setValue(i, v, false)
			end
			ok, err = pcall(run_changed, w)
		elseif text ~= nil and w.persistent ~= false then
			rawset(w, "__restored", true)
			ok, err = pcall(w.setValue, w, parsed(text, w.value))
		end
		if not ok then
			print("loadState " .. tostring(w.name) .. ": " .. tostring(err))
		end
		if text ~= nil and type(rawget(w, "changed")) == "function" then
			pace(PRESET_PACE)
		end
	end
	if task and task.cancelled then
		return
	end
	if onLoad and file.state ~= nil then
		onLoad(file.state)
	end
	if task then
		task.success = true
	end
	if type(done) == "function" then
		done(task or make_task(AsyncTask, { success = true }))
	end
end


-- A widget's value as a saved file holds it (what `land` reads back).
local function saved_text(w)
	if w.kind == "Table" then
		return table.concat(w.values or {}, " ")
	elseif type(w.value) == "boolean" then
		return w.value and "1" or "0"
	end
	return w.value
end

function saveState(path, done)
	local values = {}
	for _, w in ipairs(__ui.widgets) do
		if w.name and w.persistent ~= false then
			values[w.name] = saved_text(w)
		end
	end
	keep(path, { values = values, state = onSave and onSave() })
	local task = make_task(AsyncDataSaveTask, { success = true })
	if type(done) == "function" then
		done(task)
	end
	return task
end

function saveData(data, path, done)
	keep(path, { data = data })
	local task = make_task(AsyncDataSaveTask, { success = true })
	if type(done) == "function" then
		done(task)
	end
	return task
end

-- Milliseconds between looks at the editor's answer to a pick.
local PICK_PACE = 50

-- browseForFile(mode, title, initial, filter, done): the editor asks the
-- player for a file of the filter's type among those saved for this
-- instrument; `done` gets its name. A cancelled pick calls nothing.
function browseForFile(mode, _title, _initial, filter, done)
	local task = make_task(AsyncBrowseForFileTask, { success = false, result = nil })
	local ext = tostring(filter or ""):match("%*(%.[%w_]+)") or ""
	local id = __host and __host(Action.PickFile, mode == "save" and 1 or 0, ext)
	if type(id) ~= "number" or id <= 0 or type(done) ~= "function" then
		return task
	end
	spawn(function()
		while not task.cancelled do
			local answer = __host(Action.PickedFile, id)
			if task.cancelled then
				return
			end
			if type(answer) == "string" then
				task.result = answer
				task.success = true
				return done(task)
			elseif answer ~= nil then
				return
			end
			wait(PICK_PACE)
		end
	end)
	return task
end

function loadState(path, done)
	local task = make_task(AsyncTask, { success = false })
	local file = stored[bank_path(path)] or __file(bank_path(path))
	if not (file and file.values) then
		return task
	end
	if initializing then
		-- Init runs off the audio thread, and the project's saved values
		-- and state land after it, so they win over a default preset.
		land(file, done, function() end, task)
		return task
	end
	-- Once running, the preset lands after the call returns, as UVI's async
	-- `_loadState` task does. From a control move it lands at once, all its
	-- values together as UVI's do: the host slices the task to the block's
	-- budget (a VWinds preset is ~130 values; paced, a move made within
	-- 1.5 s of picking it was overwritten). From any other callback, which
	-- runs unsliced, one control's callbacks every PRESET_PACE ms of audio,
	-- so a preset's callbacks (VWinds, up to 4 ms each) never pile into one
	-- block.
	local pace = __editing and function() end or wait
	spawn(function()
		wait(PRESET_PACE)
		if not task.cancelled then
			land(file, done, pace, task)
		end
	end)
	return task
end

-- UVI voice parameter constants and `setVoiceParameter(paramId, voiceId, value, relative, immediate)`.
SampleStartMillisecond = "SampleStartMillisecond"
VoiceParameter = {
	SampleStartMillisecond = "SampleStartMillisecond",
	Volume = "Volume",
	VolumedB = "VolumedB",
	Tune = "Tune",
	Detune = "Detune",
	Pan = "Pan",
	FadeIn = "FadeIn",
	FadeOut = "FadeOut",
}

function setSampleOffset(id, ms)
	host_call("SetEventPar", id, START_OFFSET, math.floor(math.max(0, ms or 0) * 1000))
end

function setVoiceParameter(paramId, voiceId, value, relative, immediate)
	if voiceId == nil then
		return
	end
	local key = type(paramId) == "string" and string.lower(paramId) or paramId
	local val = tonumber(value) or 0
	if key == "samplestartmillisecond" or key == "sampleoffset" or key == "samplestart" or key == 0 then
		setSampleOffset(voiceId, val)
	elseif key == "volume" or key == "gain" or key == 1 then
		changeVolume(voiceId, val, relative, immediate)
	elseif key == "volumedb" or key == "gaindb" or key == 2 then
		changeVolumedB(voiceId, val, relative, immediate)
	elseif key == "tune" or key == "detune" or key == "pitch" or key == 3 then
		changeTune(voiceId, val, relative, immediate)
	elseif key == "pan" or key == 4 then
		changePan(voiceId, val, relative, immediate)
	elseif key == "fadein" or key == 5 then
		fadein(voiceId, val)
	elseif key == "fadeout" or key == 6 then
		fadeout(voiceId, val)
	end
end

-- UVI's keyboard colours (`setKeyColour`): the key's ARGB goes to the host
-- as `SetKeyColor`, and `SetKeyType` 1 marks it as the script's (0 after
-- `resetKeyColour`), so a transparent colour still says something: UVI's
-- api has transparent white (#00FFFFFF) mark a valid key and transparent
-- black (#00000000) one that is not. A colour is a name, "RRGGBB" or
-- "AARRGGBB", with or without "#".
local KEY_COLOURS = {
	grey = 0xFF808080, gray = 0xFF808080, darkgrey = 0xFF404040, darkgray = 0xFF404040,
	red = 0xFFFF0000, darkred = 0xFF8B0000,
	blue = 0xFF0000FF, green = 0xFF00FF00, yellow = 0xFFFFFF00,
	orange = 0xFFFFA500, cyan = 0xFF00FFFF, magenta = 0xFFFF00FF,
	purple = 0xFF800080, white = 0xFFFFFFFF, black = 0xFF000000,
	none = 0, transparent = 0,
}

local function parse_key_colour(colour)
	if type(colour) == "number" then
		return math.floor(colour)
	end
	if type(colour) ~= "string" then
		return 0
	end
	local s = string.lower(colour):gsub("^%s+", ""):gsub("%s+$", "")
	if KEY_COLOURS[s] then
		return KEY_COLOURS[s]
	end
	local hex = s:gsub("^#", ""):gsub("^0x", "")
	local n = tonumber(hex, 16)
	if not n then
		return 0
	end
	if #hex == 6 then
		n = 0xFF000000 + n
	end
	return n
end

local function key_of(key)
	local k = tonumber(key)
	if not k then return nil end
	k = math.floor(k)
	if k < 0 or k > 127 then return nil end
	return k
end

function setKeyColour(key, colour)
	local k = key_of(key)
	if not k then return end
	host_call("SetKeyColor", k, parse_key_colour(colour))
	host_call("SetKeyType", k, 1)
end

function resetKeyColour(key)
	local k = key_of(key)
	if key ~= nil and not k then return end
	for n = k or 0, k or 127 do
		host_call("SetKeyColor", n, 0)
		host_call("SetKeyType", n, 0)
	end
end

local key_pressed_supported = false
function setKeyPressed(key, pressed)
	local k = tonumber(key)
	if not k then return end
	k = math.floor(k)
	if k < 0 or k > 127 then return end
	if not key_pressed_supported and Action.SetKeyPressedSupport then
		key_pressed_supported = true
		host_call("SetKeyPressedSupport", 1)
	end
	local on = pressed == true or (type(pressed) == "number" and pressed ~= 0)
	host_call("SetKeyPressed", k, on and 1 or 0)
end

-- External host/editor sync: updates `el.params` and triggers `__watch` without
-- echoing back into `host_call`.
local function each_el(e, f)
	if not e then return end
	f(e)
	local fields = fields_of(e)
	for _, key in raw_ipairs(containers) do
		for _, child in raw_ipairs(container_list(fields, key)) do
			each_el(child, f)
		end
	end
end

local function notify_param(el, name, val)
	local was = el.params[name]
	el.params[name] = val
	if was ~= val and __watch then
		__watch(el, name)
	end
end

local GROUP_SYNC_NAMES = { [0] = "Gain", [1] = "Pan", [2] = "Tune", [3] = "Mute" }
local BUS_SYNC_NAMES = { [0] = "Gain", [1] = "Pan", [2] = "Mute" }
local ENV_SYNC_NAMES = {
	[0] = { "AttackTime", "Attack" },
	[1] = { "HoldTime", "Hold" },
	[2] = { "DecayTime", "Decay" },
	[3] = { "SustainLevel", "Sustain" },
	[4] = { "ReleaseTime", "Release" },
}
local LFO_SYNC_NAMES = {
	[0] = { "WaveFormType", "Waveform", "WaveForm" },
	[1] = { "Freq", "Rate", "Frequency", "Speed" },
	[2] = { "DelayTime", "FadeTime", "Delay" },
	[3] = { "Phase" },
}

local function env_matches_sync(env, group, env_idx)
	if type(env) ~= "table" then
		return false
	end
	if type(env[1]) == "number" then
		return env[1] == group and (env[2] == nil or env[2] == env_idx or (env_idx == -1 and env[2] == 0))
	end
	for i = 2, #env do
		local pair = env[i]
		if type(pair) == "table" and pair[1] == group and pair[2] == env_idx then
			return true
		end
	end
	return false
end

local function lfo_matches_sync(lfo, group, lfo_idx)
	if type(lfo) ~= "table" then
		return false
	end
	if type(lfo[1]) == "number" then
		return lfo[1] == group and lfo[2] == lfo_idx
	end
	for i = 2, #lfo do
		local pair = lfo[i]
		if type(pair) == "table" and pair[1] == group and pair[2] == lfo_idx then
			return true
		end
	end
	return false
end

function __sync_external(tag, a, b, c, d, val)
	if not Program then return end
	if tag == 0 then
		local name = GROUP_SYNC_NAMES[b]
		if not name then return end
		local v = b == 3 and (val ~= 0) or val
		each_el(Program, function(el)
			local f = fields_of(el)
			if type(f.group) == "number" and f.group == a then
				notify_param(el, name, v)
			end
		end)
	elseif tag == 1 then
		local name = BUS_SYNC_NAMES[b]
		if not name then return end
		local v = b == 2 and (val ~= 0) or val
		each_el(Program, function(el)
			local f = fields_of(el)
			if type(f.bus) == "number" and f.bus == a then
				notify_param(el, name, v)
			end
		end)
	elseif tag == 2 then
		local v = val ~= 0
		each_el(Program, function(el)
			local fx = fields_of(el).fx
			if fx and fx[1] == a and fx[2] == b and fx[3] == c then
				notify_param(el, "Bypass", v)
			end
		end)
	elseif tag == 3 then
		each_el(Program, function(el)
			local f = fields_of(el)
			local fx = f.fx
			if fx and fx[1] == a and fx[2] == b and fx[3] == c then
				local matched = false
				for pname, entry in pairs(f.knobs or EMPTY) do
					if entry == d then
						notify_param(el, pname, val)
						matched = true
					end
				end
				if not matched and d == 0 and el.params.Volume ~= nil then
					notify_param(el, "Volume", val)
				end
			end
		end)
	elseif tag == 4 then
		local names = ENV_SYNC_NAMES[b]
		if not names then return end
		local target_idx = c ~= nil and c or -1
		each_el(Program, function(el)
			local f = fields_of(el)
			if env_matches_sync(f.env, a, target_idx) then
				for _, pname in ipairs(names) do
					notify_param(el, pname, val)
				end
			end
		end)
	elseif tag == 5 then
		local names = LFO_SYNC_NAMES[c]
		if not names then return end
		each_el(Program, function(el)
			local f = fields_of(el)
			if lfo_matches_sync(f.lfo, a, b) then
				for _, pname in ipairs(names) do
					notify_param(el, pname, val)
				end
			end
		end)
	elseif tag == 6 then
		local function sync_conn(conn)
			if type(conn) == "table" and conn[4] == b then
				if c ~= 0 then
					conn[6] = val ~= 0
				else
					conn[3] = val
				end
			end
		end
		for _, conn in ipairs(tree.connections or EMPTY) do
			sync_conn(conn)
		end
		each_el(Program, function(el)
			local f = fields_of(el)
			for _, item in pairs(f.modulations or EMPTY) do
				if type(item) == "table" then
					if item[4] ~= nil then
						sync_conn(item)
					else
						for _, conn in ipairs(item) do
							sync_conn(conn)
						end
					end
				end
			end
		end)
	end
end
