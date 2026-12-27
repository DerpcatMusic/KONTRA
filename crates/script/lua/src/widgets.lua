-- UVIScript's UI classes beyond what the prelude's generic widget does
-- (https://lua.uvi.net/group___u_i.html): the buttons' push, the ranges,
-- the widgets bound to a program parameter, the non-visual
-- `ParameterValue`, and the classes this host has no surface for, which
-- keep what a script sets. Each kind registers what its widget gets as it
-- is made (`__ui_init`, the prelude's hook).

local init = __ui_init
__ui_init = nil
local mark_dirty = __mark_dirty
__mark_dirty = nil
local mark_page_dirty = __mark_page_dirty
__mark_page_dirty = nil

local function default_prop(w, key, val)
	if rawget(w, key) == nil then
		rawset(w, key, val)
	end
end

-- Declared UVI widget property tables used for constructor normalization and
-- live face/UI serialization (colours stay `nil` unless authored by the script).
local WIDGET_PROPS = {
	Widget = { "interceptsMouseClicks", "persistent" },
	AudioMeter = { "foregroundColour", "overColour" },
	Button = { "dragAndDropText", "triggeredOnMouseDown" },
	OnOffButton = { "triggeredOnMouseDown" },
	DnDArea = { "droppingColour" },
	FileSelector = {
		"arrowColour",
		"highlightColour",
		"scrollBarBackgroundColour",
		"scrollBarThumbColour",
		"scrollBarTrackColour",
	},
	Knob = { "outlineColour" },
	Label = { "backgroundColourWhenEditing", "minimumHorizontalScale", "textColourWhenEditing" },
	Menu = {
		"arrowColour",
		"hierarchical",
		"menuHeight",
		"minimumHorizontalScale",
		"outlineColour",
		"popupBackgroundColour",
		"popupHighlightedBackgroundColour",
		"popupHighlightedTextColour",
		"popupTextColour",
	},
	NumBox = { "minimumHorizontalScale" },
	Slider = { "thumbColour", "trackColour" },
	Table = { "innerEdgeColour" },
	Viewport = { "scrollBarBackgroundColour", "scrollBarThumbColour", "scrollBarTrackColour" },
	WaveView = {
		"axisColour",
		"channelSeparatorColour",
		"hiWaveColour",
		"lowWaveColour",
		"playbackCursorColour",
		"sampleNameBackgroundColour",
		"sampleNameColour",
		"showPeak",
		"showRms",
	},
	XY = { "canOnlyDragHandle", "handleColour" },
}

-- Normalizes class-specific numeric/boolean properties from `WIDGET_PROPS`.
local function normalize_props(w, kind)
	local list = WIDGET_PROPS[kind]
	if not list then
		return
	end
	for _, key in ipairs(list) do
		local v = rawget(w, key)
		if v ~= nil then
			if key == "minimumHorizontalScale" or key == "menuHeight" then
				local n = tonumber(v)
				if n ~= nil then
					rawset(w, key, n)
				end
			elseif key == "triggeredOnMouseDown" or key == "hierarchical" or key == "showPeak"
				or key == "showRms" or key == "canOnlyDragHandle" or key == "interceptsMouseClicks"
				or key == "persistent"
			then
				rawset(w, key, v == true)
			end
		end
	end
end

local function range(w)
	w.setRange = function(self, min, max)
		rawset(self, "min", tonumber(min) or self.min)
		rawset(self, "max", tonumber(max) or self.max)
		if mark_dirty then
			mark_dirty(self, true)
		end
	end
end

local function lottie(w, needs_mode)
	w.setLottieAnimation = function(self, path, mode)
		if needs_mode and mode == nil then
			error("setLottieAnimation: the mode is required")
		end
		rawset(self, "lottieAnimation", path)
		rawset(self, "lottieMode", mode == "trigger" and "trigger" or "toggle")
	end
end

-- Parameter ids are assigned in the order widgets are made.
local next_param = 0
local function param(w)
	next_param = next_param + 1
	rawset(w, "paramId", next_param)
	if rawget(w, "mapper") == nil then
		rawset(w, "mapper", Mapper.Linear)
	end
	if rawget(w, "unit") == nil then
		rawset(w, "unit", Unit.Generic)
	end
	if rawget(w, "exported") == nil then
		rawset(w, "exported", false)
	end
end

for _, kind in ipairs({ "Knob", "Slider", "NumBox" }) do
	init[kind] = function(w)
		param(w)
		range(w)
		lottie(w, false)
		normalize_props(w, kind)
	end
end
init.Label = function(w)
	default_prop(w, "interceptsMouseClicks", true)
	default_prop(w, "persistent", true)
	normalize_props(w, "Label")
end
init.DnDArea = function(w)
	default_prop(w, "interceptsMouseClicks", true)
	normalize_props(w, "DnDArea")
end
init.Table = function(w)
	default_prop(w, "interceptsMouseClicks", true)
	default_prop(w, "persistent", true)
	normalize_props(w, "Table")
end
init.Menu = function(w)
	param(w)
	default_prop(w, "hierarchical", false)
	normalize_props(w, "Menu")
end
init.MultiStateButton = init.Menu
init.OnOffButton = function(w)
	param(w)
	lottie(w, true)
	default_prop(w, "triggeredOnMouseDown", false)
	normalize_props(w, "OnOffButton")
end
init.Button = function(w)
	lottie(w, true)
	default_prop(w, "triggeredOnMouseDown", false)
	default_prop(w, "dragAndDropText", "")
	normalize_props(w, "Button")
	-- A simulated press runs `changed` with no modifier keys.
	w.push = function(self, call)
		if call ~= false then
			local changed = rawget(self, "changed")
			if type(changed) == "function" then
				changed(self, nil)
			end
		end
	end
end

-- A widget bound to a program parameter mirrors it: `value` reads the
-- parameter, and the widget never runs `changed`.
local watchers = setmetatable({}, { __mode = "k" })
-- What the editor reads of a bound widget: the parameter's value as a
-- number (a boolean as 0 or 1), over a range from 0 to the larger of 1 and
-- the value, as the prelude's parameter definitions have it.
local function sync(w)
	local target = rawget(w, "__target")
	if not target then return end
	local raw = target[1]:getParameter(target[2])
	local is_bool = type(raw) == "boolean"
	local is_pmenu = rawget(w, "kind") == "ParamMenu"
	local value = is_bool and ((is_pmenu and (raw and 2 or 1)) or (raw and 1 or 0)) or raw
	if type(value) == "number" then
		local was = rawget(w, "__value")
		rawset(w, "__value", value)
		if was ~= value and mark_dirty then
			mark_dirty(w, false)
		end
		if rawget(w, "min") == nil then
			local lo, hi = 0, math.max(1, value)
			local defs = target[1].parameterDefinitions
			if type(defs) == "table" then
				for _, d in ipairs(defs) do
					if d.id == target[2] or d.name == target[2] then
						lo = tonumber(d.min) or lo
						hi = tonumber(d.max) or hi
						if rawget(w, "default") == nil and d.default ~= nil then
							rawset(w, "default", tonumber(d.default))
						end
						if rawget(w, "kind") == "ParamMenu" and #(rawget(w, "items") or {}) == 0 then
							if type(d.items) == "table" and #d.items > 0 then
								rawset(w, "items", d.items)
							elseif is_bool then
								rawset(w, "items", { "Off", "On" })
							elseif hi > lo and hi - lo <= 32 and math.floor(lo) == lo and math.floor(hi) == hi then
								local list = {}
								for i = lo, hi do table.insert(list, tostring(i)) end
								rawset(w, "items", list)
							end
						end
						break
					end
				end
			end
			if rawget(w, "kind") == "ParamMenu" and #(rawget(w, "items") or {}) == 0 and is_bool then
				rawset(w, "items", { "Off", "On" })
			end
			rawset(w, "min", lo)
			rawset(w, "max", hi)
		end
	end
end
local resolve_elements = __resolve_elements
__resolve_elements = nil

local function split_combined_path(spec)
	local colon = string.find(spec, ":", 1, true)
	if colon then
		return string.sub(spec, 1, colon - 1), string.sub(spec, colon + 1)
	end
	local norm = string.gsub(spec, "\\", "/")
	local last_slash = nil
	local idx = 1
	while true do
		local found = string.find(norm, "/", idx, true)
		if not found then break end
		last_slash = found
		idx = found + 1
	end
	if not last_slash then
		return nil, nil
	end
	return string.sub(norm, 1, last_slash - 1), string.sub(norm, last_slash + 1)
end

local function resolve(element, name)
	local elements
	if type(element) == "string" then
		local path = element
		if name == nil then
			local p, param = split_combined_path(element)
			if not p or param == "" then
				error("bind: missing parameter in path '" .. element .. "'")
			end
			path, name = p, param
		end
		elements = resolve_elements and resolve_elements(path) or {}
		if #elements == 0 then
			error("bind: no element at '" .. path .. "'")
		end
	elseif (type(element) == "table" or type(element) == "userdata") and element.hasParameter then
		elements = { element }
	else
		error("bind: missing parameter '" .. tostring(name) .. "'")
	end
	if type(name) ~= "string" or name == "" then
		error("bind: missing parameter '" .. tostring(name) .. "'")
	end
	local valid = {}
	for _, el in ipairs(elements) do
		if el.hasParameter and el:hasParameter(name) then
			table.insert(valid, el)
		end
	end
	if #valid == 0 then
		error("bind: missing parameter '" .. tostring(name) .. "'")
	end
	return { valid[1], name, valid }
end

local function targets_equal(a, b)
	if not a or not b or a[2] ~= b[2] then
		return false
	end
	local la, lb = a[3] or { a[1] }, b[3] or { b[1] }
	if #la ~= #lb then
		return false
	end
	for i = 1, #la do
		if la[i] ~= lb[i] then
			return false
		end
	end
	return true
end

local function detach_watcher(self, target)
	if not target then return end
	local pname = target[2]
	for _, el in ipairs(target[3] or { target[1] }) do
		local by = watchers[el]
		local list = by and by[pname]
		if list then
			for i = #list, 1, -1 do
				if list[i] == self then
					table.remove(list, i)
				end
			end
		end
	end
end

local broadcasting_widget = nil
local broadcast_dirty = false
local broadcast_notified = nil

__write_target = function(self, target, v, run)
	local elements = target[3] or { target[1] }
	local pname = target[2]
	local prev_widget, prev_dirty, prev_notified = broadcasting_widget, broadcast_dirty, broadcast_notified
	broadcasting_widget = self
	broadcast_dirty = false
	broadcast_notified = {}
	local ok, err = pcall(function()
		for _, el in ipairs(elements) do
			el:setParameter(pname, v)
		end
	end)
	local dirty = broadcast_dirty
	broadcasting_widget = prev_widget
	broadcast_dirty = prev_dirty
	broadcast_notified = prev_notified
	if not ok then
		error(err, 0)
	end
	sync(self)
	if rawget(self, "kind") == "ParameterValue" and run ~= false and (dirty or run == __FORCE) then
		local changed = rawget(self, "changed")
		if type(changed) == "function" then
			changed(self)
		end
	end
end

local function bindable(w, fields)
	-- Unbound: no value until it is bound.
	rawset(w, "__value", nil)
	if rawget(w, "kind") == "ParamMenu" and type(fields[4]) == "table" then
		rawset(w, "items", fields[4])
	end
	w.bind = function(self, element, name)
		local target = resolve(element, name)
		local was = rawget(self, "__target")
		if targets_equal(was, target) then
			return
		end
		detach_watcher(self, was)
		rawset(self, "__target", target)
		sync(self)
		local pname = target[2]
		for _, el in ipairs(target[3]) do
			local by = watchers[el] or {}
			watchers[el] = by
			by[pname] = by[pname] or {}
			table.insert(by[pname], self)
		end
	end
	local first, second, third = fields[1], fields[2], fields[3]
	local explicit_el = fields.element or fields.path
	local explicit_param = fields.parameter or fields.param
	if explicit_el ~= nil then
		w:bind(explicit_el, explicit_param or third or second)
	elseif (type(first) == "table" or type(first) == "userdata") and type(second) == "string" then
		w:bind(first, second)
	elseif type(first) == "string" and (type(second) == "table" or type(second) == "userdata") and type(third) == "string" then
		w:bind(second, third)
	elseif type(first) == "string" and type(second) == "string" then
		if type(third) == "string" then
			w:bind(second, third)
		else
			w:bind(first, second)
		end
	elseif type(first) == "string" and second == nil
		and (string.find(first, "/", 1, true) ~= nil or string.find(first, ":", 1, true) ~= nil)
	then
		w:bind(first)
	end
end
for _, kind in ipairs({ "ParamKnob", "ParamSlider", "ParamOnOffButton", "ParamMenu", "ParamNumBox" }) do
	init[kind] = function(w, fields)
		bindable(w, fields)
		normalize_props(w, kind)
		if kind == "ParamKnob" or kind == "ParamSlider" then
			range(w)
			lottie(w, false)
		end
		if kind == "ParamOnOffButton" then
			lottie(w, true)
		end
	end
end
init.ParameterValue = function(w, fields)
	bindable(w, fields)
	w.toString = function(self)
		return tostring(self.value)
	end
end
-- A parameter that changed runs the `changed` of each `ParameterValue` on it.
__watch = function(element, name)
	local list = watchers[element] and watchers[element][name]
	for _, w in ipairs(list or {}) do
		sync(w)
		if w == broadcasting_widget then
			broadcast_dirty = true
		elseif rawget(w, "kind") == "ParameterValue" then
			if not broadcast_notified or not broadcast_notified[w] then
				if broadcast_notified then
					broadcast_notified[w] = true
				end
				local changed = rawget(w, "changed")
				if type(changed) == "function" then
					changed(w)
				end
			end
		end
	end
end
-- Once when the interface is built (deduplicated across multi-target wildcard watchers).
__ui_built = function()
	local seen = {}
	for _, by in pairs(watchers) do
		for _, list in pairs(by) do
			for _, w in ipairs(list) do
				if not seen[w] then
					seen[w] = true
					local changed = rawget(w, "kind") == "ParameterValue" and rawget(w, "changed")
					if type(changed) == "function" then
						pcall(changed, w)
					end
				end
			end
		end
	end
end

-- Classes with no surface here keep what a script sets and answer what
-- their methods return.
init.WaveView = function(w)
	default_prop(w, "showPeak", true)
	default_prop(w, "showRms", false)
	normalize_props(w, "WaveView")
	w.bind = function(self, oscillator)
		rawset(self, "__oscillator", oscillator)
		if type(oscillator) == "userdata" or type(oscillator) == "table" then
			rawset(self, "__osc_slot", oscillator.index or 1)
		end
	end
end
init.Viewport = function(w)
	normalize_props(w, "Viewport")
	w.setViewPosition = function(self, x, y)
		rawset(self, "viewX", tonumber(x) or 0)
		rawset(self, "viewY", tonumber(y) or 0)
		if mark_dirty then
			mark_dirty(self, true)
		end
	end
end
local function elem_fields(el)
	if type(el) == "userdata" then
		local mt = getmetatable(el)
		return mt and mt.__newindex
	end
	return el
end

init.AudioMeter = function(w, fields)
	normalize_props(w, "AudioMeter")
	-- AudioMeter(name, element, isVertical, busId, useOutput)
	local el = fields[2]
	rawset(w, "element", el)
	rawset(w, "isVertical", fields[3] == true)
	rawset(w, "busId", fields[4])
	rawset(w, "useOutput", fields[5] == true)
	local f = elem_fields(el)
	if type(f) == "table" then
		if el == Program then
			rawset(w, "__meter_scope", "program")
			rawset(w, "__meter_ordinal", 0)
		elseif f.keygroups ~= nil then
			rawset(w, "__meter_scope", "layer")
			rawset(w, "__meter_ordinal", math.max(0, (f.index or 1) - 1))
		elseif f.oscillators ~= nil then
			rawset(w, "__meter_scope", "keygroup")
			rawset(w, "__meter_ordinal", f.group or 0)
		else
			rawset(w, "__meter_scope", "oscillator")
			rawset(w, "__meter_ordinal", math.max(0, (f.index or 1) - 1))
		end
	end
	lottie(w, false)
end
local function file_list(w)
	local items = rawget(w, "items")
	if type(items) == "table" and #items > 0 then
		return items
	end
	local files = rawget(w, "files")
	if type(files) == "table" and #files > 0 then
		return files
	end
	return nil
end

init.FileSelector = function(w, fields)
	normalize_props(w, "FileSelector")
	if type(fields) == "table" then
		if type(fields.basepath) == "string" then
			rawset(w, "basepath", fields.basepath)
		elseif type(fields.basePath) == "string" then
			rawset(w, "basepath", fields.basePath)
		end
		if type(fields.files) == "table" then
			rawset(w, "files", fields.files)
		end
	end
	local function step(self, delta)
		local list = file_list(self)
		if not list or #list == 0 then
			return
		end
		local cur = tonumber(rawget(self, "__value")) or 0
		if cur < 1 then
			cur = 1
		end
		local idx = ((math.floor(cur) - 1 + delta) % #list) + 1
		local picked = list[idx]
		rawset(self, "__value", idx)
		if type(picked) == "string" then
			rawset(self, "__text", picked)
			rawset(self, "selectedFile", picked)
		end
		if mark_dirty then
			mark_dirty(self, false)
		end
		local cb = rawget(self, "changed")
		if type(cb) == "function" then
			cb(self)
		end
	end
	w.prev = function(self)
		step(self or w, -1)
	end
	w.next = function(self)
		step(self or w, 1)
	end
	w.setFiles = function(self, files)
		rawset(self, "files", type(files) == "table" and files or {})
		rawset(self, "items", rawget(self, "files"))
		if mark_dirty then
			mark_dirty(self, true)
		end
	end
	w.getFiles = function(self)
		return file_list(self) or {}
	end
end

local function xy_norm(p)
	if type(p) ~= "table" then
		return 0.5
	end
	local lo = tonumber(p.min) or 0
	local hi = tonumber(p.max) or 1
	local cur = tonumber(p.value)
	if cur == nil then
		cur = tonumber(p.default) or lo
	end
	if hi == lo then
		return 0.5
	end
	return math.min(math.max((cur - lo) / (hi - lo), 0), 1)
end

local function xy_write_param(p, u)
	if type(p) ~= "table" then
		return
	end
	local lo = tonumber(p.min) or 0
	local hi = tonumber(p.max) or 1
	local clamped = math.min(math.max(tonumber(u) or 0, 0), 1)
	local v = lo + clamped * (hi - lo)
	if rawget(p, "integer") == true then
		v = math.floor(v + 0.5)
	end
	if type(p.setValue) == "function" then
		p:setValue(v, __FORCE)
	else
		p.value = v
	end
end

init.XY = function(w, fields)
	default_prop(w, "canOnlyDragHandle", false)
	normalize_props(w, "XY")
	local px = fields[1] or fields.paramX
	local py = fields[2] or fields.paramY
	rawset(w, "paramX", px)
	rawset(w, "paramY", py)
	local vals = { xy_norm(px), xy_norm(py) }
	rawset(w, "values", vals)
	rawset(w, "__table_size", 2)
	w.setValue = function(self, index, u, call)
		local i = tonumber(index)
		if i == nil then
			return
		end
		i = math.floor(i + 0.5)
		if i ~= 1 and i ~= 2 then
			return
		end
		local clamped = math.min(math.max(tonumber(u) or 0, 0), 1)
		vals[i] = clamped
		local target = i == 1 and rawget(self, "paramX") or rawget(self, "paramY")
		xy_write_param(target, clamped)
		if mark_dirty then
			mark_dirty(self, false)
		end
		if call ~= false then
			local cb = rawget(self, "changed")
			if type(cb) == "function" then
				cb(self, i)
			end
		end
	end
	w.getValue = function(self, index)
		local i = tonumber(index)
		if i == 1 or i == 2 then
			return vals[i]
		end
		return vals[1]
	end
end

-- The page's functions.
function setHeight(h)
	__ui.height = tonumber(h) or __ui.height
	if mark_page_dirty then
		mark_page_dirty()
	end
end
-- A widget moved to a place on the automatic grid (1-based).
function moveControl(w, column, row)
	rawset(w, "gridColumn", column)
	rawset(w, "gridRow", row)
	if mark_dirty then
		mark_dirty(w, true)
	end
end
