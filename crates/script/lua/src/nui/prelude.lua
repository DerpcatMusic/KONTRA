-- Kontakt 8 `native_ui` as a renderer of plain trees. A `@F{...}` (rewritten
-- `__nui(F, {...})`) is a node not yet expanded: `__render` expands the
-- entry's tree top-down, calling each component with its props, so the
-- contexts a parent provides reach its children. Hooks (`create_state`) are
-- kept by the node's path in the tree, so a state lives across renders.
-- The result holds primitives only: { kind, props, mods, children }.

-- Kontakt's addition to the table library.
function table.shallow_copy(t)
	local c = {}
	for k, v in pairs(t) do
		c[k] = v
	end
	return c
end

-- Kontakt's Lua rounds to integers: `math.ceil(-0.5)` is 0, never the
-- -0 a float keeps, which a page's `tostring` would show as "-0".
local ceil, floor = math.ceil, math.floor
function math.ceil(x)
	return ceil(x) + 0
end
function math.floor(x)
	return floor(x) + 0
end

local Node = {}
-- Any method on a node is a modifier: recorded, in order, and chained.
Node.__index = function(_, name)
	return function(self, ...)
		local mods = rawget(self, "mods")
		mods[#mods + 1] = { name, ... }
		return self
	end
end

function __nui(f, props)
	if f == nil then
		error("unknown component", 2)
	end
	return setmetatable({ f = f, props = props or {}, mods = {} }, Node)
end

local function is_node(v)
	return getmetatable(v) == Node
end

-- A node's positional items in order, past the holes a `@{ cond and x }`
-- leaves when it is nil.
local function positional(t)
	local last = 0
	for k in pairs(t) do
		if type(k) == "number" and k > last then
			last = k
		end
	end
	local out = {}
	for i = 1, last do
		if t[i] ~= nil and t[i] ~= false then
			out[#out + 1] = t[i]
		end
	end
	return out
end

-- Colours: 0..255 channels and an alpha 0..1; `ui.Color(0xAARRGGBB)` too.
local Color = {}
Color.__index = Color
local function color(r, g, b, a)
	return setmetatable({ __color = true, r = r, g = g, b = b, a = a or 1 }, Color)
end
function Color:opacity(a)
	return color(self.r, self.g, self.b, self.a * a)
end
local named = {
	white = color(255, 255, 255),
	black = color(0, 0, 0),
	red = color(255, 0, 0),
	blue = color(0, 0, 255),
	grey = color(128, 128, 128),
	gray = color(128, 128, 128),
	none = color(0, 0, 0, 0),
}
local ColorType = setmetatable({}, {
	__index = named,
	__call = function(_, r, g, b, a)
		if g == nil then
			local n = r or 0
			return color(bit32.band(bit32.rshift(n, 16), 255), bit32.band(bit32.rshift(n, 8), 255), bit32.band(n, 255), bit32.band(bit32.rshift(n, 24), 255) / 255)
		end
		return color(r, g, b, a)
	end,
})

-- Rendering state: the node being expanded, its hooks, the states kept.
-- Each component call is an instance, kept by its path: what it was called
-- with and the parameters it read, so a change re-renders only the
-- instances that read what changed (`__update`).
local states = {}
local computeds = {}
local ctx_hooks = {}
local data_ver = {}
local inst_props_ver = {}
local instances = {}
local current = { path = "", hook = 0, context = {}, reads = {}, instance = "", in_component = false }
-- Instances whose state changed since they last rendered.
local stale = {}
__dirty = false

-- The functions native_ui made to be read (a state's, a computed, a
-- context's): only these are read while drawing; any other function a
-- page passes (a setter, a gesture's) is a callback, never called then.
local getters = setmetatable({}, { __mode = "k" })
local function getter(f)
	getters[f] = true
	return f
end

local function hook_key()
	current.hook = current.hook + 1
	return current.path .. "#" .. current.hook
end

local ui = { Color = ColorType, no_style = {} }
for _, name in ipairs({
	"ZStack",
	"HStack",
	"VStack",
	"ScrollView",
	"Text",
	"Rectangle",
	"RoundedRectangle",
	"Circle",
	"Image",
	"Spacer",
	"Ring",
	"ForEach",
	"Canvas",
	"TextInput",
}) do
	ui[name] = { __primitive = name }
end
function ui.create_state(initial)
	local key = hook_key()
	local s = states[key]
	if s == nil then
		local owner = current.instance
		s = { value = initial, ver = 0 }
		s.get = getter(function()
			if current.state_reads then
				current.state_reads[s] = s.ver
			end
			return s.value
		end)
		s.set = function(v)
			if s.value ~= v then
				s.value = v
				s.ver = s.ver + 1
				stale[owner] = true
				__dirty = true
			end
		end
		states[key] = s
	end
	return s.get, s.set
end
local function make_computed(cell, owner)
	cell.get = getter(function()
		local fresh = cell.has_value
		if fresh and owner ~= nil and cell.props_ver ~= (inst_props_ver[owner] or 0) then
			fresh = false
		end
		if fresh then
			for id, seen in pairs(cell.param_reads) do
				if (data_ver[id] or 0) ~= seen then
					fresh = false
					break
				end
			end
		end
		if fresh then
			for s, seen in pairs(cell.state_reads) do
				if s.ver ~= seen then
					fresh = false
					break
				end
			end
		end
		if fresh then
			for c, seen in pairs(cell.ctx_reads) do
				local cur_v = current.context[c]
				if cur_v == nil then
					cur_v = c.default
				end
				if cur_v ~= seen then
					fresh = false
					break
				end
			end
		end
		if not fresh then
			local sub_reads = {}
			local sub_state_reads = {}
			local sub_ctx_reads = {}
			local saved = current
			current = {
				path = saved.path,
				hook = 0,
				context = saved.context,
				reads = sub_reads,
				state_reads = sub_state_reads,
				ctx_reads = sub_ctx_reads,
				instance = saved.instance,
				in_component = false,
			}
			local ok, val = pcall(cell.fn)
			current = saved
			if not ok then
				error(val, 0)
			end
			local param_reads = {}
			for id in pairs(sub_reads) do
				param_reads[id] = data_ver[id] or 0
			end
			cell.value = val
			cell.has_value = true
			cell.param_reads = param_reads
			cell.state_reads = sub_state_reads
			cell.ctx_reads = sub_ctx_reads
			if owner ~= nil then
				cell.props_ver = inst_props_ver[owner] or 0
			end
		end
		for id in pairs(cell.param_reads) do
			current.reads[id] = true
		end
		if current.state_reads then
			for s, ver in pairs(cell.state_reads) do
				current.state_reads[s] = ver
			end
		end
		if current.ctx_reads then
			for c, val in pairs(cell.ctx_reads) do
				current.ctx_reads[c] = val
			end
		end
		return cell.value
	end)
	return cell.get
end
function ui.create_computed(f)
	if current.in_component then
		local key = hook_key()
		local owner = current.instance
		local cell = computeds[key]
		if cell == nil then
			cell = {
				fn = f,
				has_value = false,
				value = nil,
				param_reads = {},
				state_reads = {},
				ctx_reads = {},
				props_ver = inst_props_ver[owner] or 0,
			}
			make_computed(cell, owner)
			computeds[key] = cell
		else
			cell.fn = f
		end
		return cell.get
	end
	local cell = {
		fn = f,
		has_value = false,
		value = nil,
		param_reads = {},
		state_reads = {},
		ctx_reads = {},
		props_ver = nil,
	}
	return make_computed(cell, nil)
end
function ui.create_effect(f) end
function ui.create_context(default)
	return { default = default }
end
-- A getter, as `create_state`'s: the value its nearest provider gave.
function ui.use_context(c)
	local v = current.context[c]
	if v == nil then
		v = c.default
	end
	if current.in_component then
		local key = hook_key()
		local h = ctx_hooks[key]
		if h == nil then
			h = { c = c, value = v }
			h.get = getter(function()
				if current.ctx_reads then
					current.ctx_reads[h.c] = h.value
				end
				return h.value
			end)
			ctx_hooks[key] = h
		else
			h.c = c
			h.value = v
		end
		return h.get
	end
	return getter(function()
		if current.ctx_reads then
			current.ctx_reads[c] = v
		end
		return v
	end)
end
function ui.is_enabled()
	return getter(function()
		return true
	end)
end
__warnings = {}
local warned = {}
local function warn_missing(ns, k)
	local msg = ns .. "." .. tostring(k) .. " is not provided"
	if not warned[msg] then
		warned[msg] = true
		__warnings[#__warnings + 1] = msg
	end
end

local function make_ui_stub(name)
	local stub = { __primitive = name, __stub = true }
	setmetatable(stub, {
		__call = function()
			return nil
		end,
		__index = function(_, sub)
			warn_missing("native_ui." .. name, sub)
			return make_ui_stub(name .. "." .. tostring(sub))
		end,
	})
	return stub
end

function ui.resign_focus() end
setmetatable(ui, {
	__index = function(_, k)
		local name = tostring(k)
		warn_missing("native_ui", name)
		return make_ui_stub(name)
	end,
})

-- The host's parameters by name (`__params`, set before each render),
-- indexed `ui_table` integer arrays (`__tables`), live audio meters
-- (`__meters`), and what the page wrote (`__writes`, for the host to apply).
__params, __tables, __meters, __writes = {}, {}, {}, {}
local Parameter = {}
Parameter.__index = Parameter
-- The host gives raw values (`__params`). A knob or slider reads and
-- writes 0..1 across its range, with an index or without (a page's
-- stepper passes `idx or 0`); a value edit or a table cell reads raw.
local function span(id)
	local c = __controls[id]
	if c and c.normalized and c.max > c.min then
		return c.min, c.max - c.min
	end
end
-- A menu reads and writes the index of its entry, not the entry's value:
-- Conflux's FX menus hold None as -1 and their pages read None as 0.
local function entries(id)
	local c = __controls[id]
	local e = c and c.entries
	return e and #e > 0 and e or nil
end
function Parameter:value(index)
	current.reads[self.id] = true
	local tbl = __tables[self.id]
	if tbl then
		local i = math.floor((index or 0) + 0.5)
		return tbl[i + 1] or 0
	end
	-- A text edit reads as its text, as a macro's name field does.
	local c = __controls[self.id]
	if index == nil and c and c.text then
		return c.text
	end
	local raw = __params[self.id] or 0
	local menu = entries(self.id)
	if menu then
		for i, e in ipairs(menu) do
			if e.value == raw then
				return i - 1
			end
		end
		return 0
	end
	local min, width = span(self.id)
	return min and (raw - min) / width or raw
end
function Parameter:set_value(v, index)
	local num = type(v) == "boolean" and (v and 1 or 0) or v
	local tbl = __tables[self.id]
	if tbl then
		local i = math.floor((index or 0) + 0.5)
		if i >= 0 then
			tbl[i + 1] = num
			__writes[#__writes + 1] = { self.id, num, i }
			data_ver[self.id] = (data_ver[self.id] or 0) + 1
			__dirty = true
		end
		return
	end
	local min, width = span(self.id)
	local menu = entries(self.id)
	local entry = menu and menu[math.floor(num + 0.5) + 1]
	local raw = entry and entry.value or min and min + num * width or num
	__params[self.id] = raw
	__writes[#__writes + 1] = { self.id, raw }
	data_ver[self.id] = (data_ver[self.id] or 0) + 1
	__dirty = true
end
-- The control's KSP properties, as the page's own uses read them: 0 its
-- text, 14 its value as shown, 16 its default, 17 its entries' count, 18/19/20 entry `i`'s
-- text, value and shown, 21/22 its range. From the host (`__controls`).
__controls = {}
local ENTRY = { [18] = "text", [19] = "value", [20] = "shown" }
function Parameter:ksp_control_property(property, i)
	current.reads[self.id] = true
	local c = __controls[self.id] or {}
	if ENTRY[property] then
		local e = (c.entries or {})[(i or 0) + 1]
		return e and e[ENTRY[property]]
	end
	if property == 0 then
		return c.label or ""
	elseif property == 14 then
		return c.value_text or ""
	elseif property == 16 then
		return c.default
	elseif property == 17 then
		return #(c.entries or {})
	elseif property == 21 then
		return c.min
	elseif property == 22 then
		return c.max
	end
	return nil
end
function Parameter:update_touch() end
function Parameter:end_touch() end
function Parameter:begin_midi_learn() end
function Parameter:end_midi_learn() end
function Parameter:is_touch_active()
	return false
end
function Parameter:is_midi_learn_active()
	return false
end
local kontakt = {
	connect_parameter = function(id)
		return setmetatable({ id = id }, Parameter)
	end,
	connect_level_meter = function(id)
		return {
			level_value = getter(function()
				current.reads[id] = true
				return __meters[id] or 0
			end),
		}
	end,
	create_tmp_midi_file = function()
		return ""
	end,
}

local util = {
	clamp = function(v, lo, hi)
		return math.min(math.max(v, lo), hi)
	end,
	map_range = function(v, a, b, c, d)
		if b == a then
			return c
		end
		return c + (v - a) * (d - c) / (b - a)
	end,
	partial = function(f, ...)
		local bound = { ... }
		return function(...)
			local args = { table.unpack(bound) }
			for _, a in ipairs({ ... }) do
				args[#args + 1] = a
			end
			return f(table.unpack(args))
		end
	end,
}
setmetatable(util, {
	__index = function(_, k)
		warn_missing("native_ui_util", k)
		return function()
			return nil
		end
	end,
})
__builtins = { native_ui = ui, native_ui_util = util, kontakt = kontakt }

-- Callbacks the tree holds (gestures), by number for the host.
-- `free_cbs` and `instance_cbs` recycle callback slots when an incremental
-- `__update` replaces a component subtree, preventing unbounded growth.
__callbacks = {}
-- The scope each canvas's `paint` was given in, by callback number: it
-- paints there, so what it reads renders its instance again.
local scopes = {}
local free_cbs = {}
local next_cb = 0
local instance_cbs = {}

local function alloc_cb(f)
	local id = free_cbs[#free_cbs]
	if id then
		free_cbs[#free_cbs] = nil
	else
		next_cb = next_cb + 1
		id = next_cb
	end
	__callbacks[id] = f
	local inst = current.instance
	if inst ~= nil then
		local list = instance_cbs[inst]
		if not list then
			list = {}
			instance_cbs[inst] = list
		end
		list[#list + 1] = id
	end
	return id
end

local function release_cbs(inst)
	local list = instance_cbs[inst]
	if list then
		for _, id in ipairs(list) do
			__callbacks[id] = nil
			scopes[id] = nil
			free_cbs[#free_cbs + 1] = id
		end
		instance_cbs[inst] = nil
	end
end

-- Runs callback `n` with `event`; what the page wrote meanwhile, as
-- { id, value } pairs.
function __call(n, event)
	__writes = {}
	local f = __callbacks[n]
	if f then
		f(event)
	end
	local w = __writes
	__writes = {}
	return w
end

-- A canvas's painter: what it draws, as paths for the host. `draw_path`
-- fills, then strokes, and starts a new path; a dashed line is its dashes.
local function painter()
	local p = { line_width = 1, dash_pattern = {}, __out = {}, __path = {} }
	local function color(c)
		return type(c) == "table" and c.__color and c or nil
	end
	local function emit(path, fill)
		p.__out[#p.__out + 1] = {
			path = path,
			fill = fill and color(p.fill_style) or nil,
			stroke = color(p.stroke_style),
			width = p.line_width,
		}
	end
	function p:move_to(x, y)
		self.__path[#self.__path + 1] = { "M", x, y }
	end
	function p:line_to(x, y)
		self.__path[#self.__path + 1] = { "L", x, y }
	end
	function p:cubic_to(ax, ay, bx, by, x, y)
		self.__path[#self.__path + 1] = { "C", ax, ay, bx, by, x, y }
	end
	function p:close_path()
		self.__path[#self.__path + 1] = { "Z" }
	end
	function p:draw_path()
		emit(self.__path, true)
		self.__path = {}
	end
	function p:draw_line(x1, y1, x2, y2)
		local dash, len = self.dash_pattern or {}, math.sqrt((x2 - x1) ^ 2 + (y2 - y1) ^ 2)
		if #dash == 0 or len == 0 then
			return emit({ { "M", x1, y1 }, { "L", x2, y2 } }, false)
		end
		local path, at, i, on = {}, 0, 1, true
		while at < len do
			local to = math.min(at + math.max(dash[i] or 0, 0.5), len)
			if on then
				local f, t = at / len, to / len
				path[#path + 1] = { "M", x1 + (x2 - x1) * f, y1 + (y2 - y1) * f }
				path[#path + 1] = { "L", x1 + (x2 - x1) * t, y1 + (y2 - y1) * t }
			end
			at, i, on = to, i % #dash + 1, not on
		end
		emit(path, false)
	end
	function p:draw_circle(x, y, r)
		local k = r * 0.5523
		emit({
			{ "M", x + r, y },
			{ "C", x + r, y + k, x + k, y + r, x, y + r },
			{ "C", x - k, y + r, x - r, y + k, x - r, y },
			{ "C", x - r, y - k, x - k, y - r, x, y - r },
			{ "C", x + k, y - r, x + r, y - k, x + r, y },
			{ "Z" },
		}, true)
	end
	return p
end

-- Paints canvas `n` in a `w` by `h` frame: what it drew, as
-- { path = { { op, coords... } }, fill, stroke, width } (op M, L, C or Z).
function __paint(n, w, h)
	local f = __callbacks[n]
	if not f then
		return {}
	end
	local p, saved = painter(), current
	current = scopes[n] or current
	local ok, err = pcall(f, p, { width = w, height = h })
	current = saved
	if not ok then
		error(err, 0)
	end
	return p.__out
end

local expand
local update_ctx = nil

local function within(path, outer)
	return path == outer or string.sub(path, 1, #outer + 1) == outer .. "/"
end

-- Bounded structural equality for component props, modifiers, and contexts so
-- parent meter/timer ticks reuse unchanged child subtrees without rebuilding.
local function val_eq(a, b, depth)
	if a == b then
		return true
	end
	if type(a) ~= type(b) or type(a) ~= "table" or depth <= 0 then
		return false
	end
	local ma, mb = getmetatable(a), getmetatable(b)
	if ma ~= mb then
		return false
	end
	if ma == Parameter then
		return a.id == b.id
	end
	if a.__color and b.__color then
		return a.r == b.r and a.g == b.g and a.b == b.b and a.a == b.a
	end
	if ma == Node then
		return a.f == b.f and val_eq(a.props, b.props, depth - 1) and val_eq(a.mods, b.mods, depth - 1)
	end
	for k, va in pairs(a) do
		if not val_eq(va, b[k], depth - 1) then
			return false
		end
	end
	for k in pairs(b) do
		if a[k] == nil then
			return false
		end
	end
	return true
end

local function clone_node_for_wrap(out)
	local copy = {}
	for k, val in pairs(out) do
		copy[k] = val
	end
	local mods = {}
	if out.mods then
		for i, m in ipairs(out.mods) do
			mods[i] = m
		end
	end
	copy.mods = mods
	return copy
end

-- A value a primitive draws with, its nodes expanded: a computed one
-- (one of `getters`) read now, any other function numbered as a callback.
local function plain(v, path, context, reactive)
	if is_node(v) then
		return expand(v, path, context)
	elseif type(v) == "function" and reactive and getters[v] then
		local ok, value = pcall(v)
		if ok and type(value) ~= "function" then
			return plain(value, path, context)
		end
	end
	if type(v) == "function" then
		return { __callback = alloc_cb(v) }
	elseif type(v) == "table" and v.__stub then
		return nil
	elseif type(v) == "table" and not v.__color then
		local out = {}
		for k, x in pairs(v) do
			out[k] = plain(x, path .. "." .. tostring(k), context, reactive)
		end
		return out
	end
	return v
end

local function expand_mods(mods, path, context)
	local out = {}
	for i, m in ipairs(mods) do
		local e = { m[1] }
		local reactive = string.sub(m[1], 1, 3) ~= "on_"
		for j = 2, #m do
			e[j] = plain(m[j], path .. "/m" .. i, context, reactive)
		end
		out[i] = e
	end
	return out
end

expand = function(v, path, context)
	if not is_node(v) then
		return nil
	end
	local outer = context
	-- `.context(key = k, value = v)` provides to the node's whole subtree.
	for _, m in ipairs(v.mods) do
		if m[1] == "context" and type(m[2]) == "table" then
			local next_ctx = {}
			for k, val in pairs(context) do
				next_ctx[k] = val
			end
			next_ctx[m[2].key] = m[2].value
			context = next_ctx
		end
	end
	local f = v.f
	if type(f) == "table" and f.__primitive then
		local out = { kind = f.__primitive, props = {}, children = {}, mods = expand_mods(v.mods, path, context) }
		for k, x in pairs(v.props) do
			if type(k) == "string" and k ~= "content" and k ~= "data" then
				out.props[k] = plain(x, path .. "." .. k, context, true)
			end
		end
		local paint = f.__primitive == "Canvas" and out.props.paint
		if type(paint) == "table" and paint.__callback then
			scopes[paint.__callback] = current
		end
		local children = {}
		if f.__primitive == "ForEach" then
			local data = v.props.data
			if type(data) == "function" then
				data = data()
			end
			-- Each item's content runs where the ForEach stands: its
			-- contexts, its own hooks.
			local saved = current
			current = {
				path = path .. "/each",
				hook = 0,
				context = context,
				reads = saved.reads,
				instance = saved.instance,
				in_component = false,
			}
			for i, item in ipairs(data or {}) do
				local ok, child = pcall(v.props.content, item, getter(function()
					return i
				end))
				if not ok then
					current = saved
					error(child, 0)
				end
				children[i] = child
			end
			current = saved
		else
			children = positional(v.props)
		end
		for i, c in ipairs(children) do
			local e = expand(c, path .. "/" .. i, context)
			if e then
				out.children[#out.children + 1] = e
			end
		end
		return out
	end
	-- A component sees its positional items as `props.children`.
	local props = v.props
	if props.children == nil then
		local items = positional(props)
		if #items > 0 then
			props.children = items
		end
	end
	local prev = instances[path]
	local same_inputs = prev ~= nil
		and prev.node.f == f
		and val_eq(prev.node.props, props, 6)
		and val_eq(prev.node.mods, v.mods, 6)
		and val_eq(prev.context, outer, 3)
	if update_ctx ~= nil and path ~= update_ctx.root and same_inputs and prev.out ~= nil then
		if not update_ctx.dirty_set[path] and not update_ctx.has_dirty_desc[path] then
			for p in pairs(instances) do
				if within(p, path) then
					update_ctx.kept[p] = true
				end
			end
			return prev.out
		end
	end
	if prev ~= nil and not same_inputs then
		inst_props_ver[path] = (inst_props_ver[path] or 0) + 1
	end
	release_cbs(path)
	if update_ctx ~= nil then
		update_ctx.kept[path] = true
	end
	local saved = current
	local reads = {}
	current = { path = path, hook = 0, context = context, reads = reads, instance = path, in_component = true }
	local ok, result = pcall(f, props)
	if not ok then
		current = saved
		error(result, 0)
	end
	-- Its primitives' props are its own reads: expanded in its scope.
	local expanded, out = pcall(expand, result, path .. "/", context)
	current = saved
	if not expanded then
		error(out, 0)
	end
	if out then
		-- A component whose root is another's: one root, the outer's, and
		-- the inner renders again as the outer does. Clone the outer shell
		-- before attaching this wrapper's own modifiers so a memoized inner
		-- instance's cached tree is never mutated in place.
		local inner = out.instance and instances[out.instance]
		if inner then
			inner.alias = path
			for id in pairs(inner.reads) do
				reads[id] = true
			end
			out = clone_node_for_wrap(out)
		end
		-- A component's own modifiers wrap its root; the root is the
		-- instance's, for the host to put a re-render back in place.
		-- Expand them under `path`'s instance scope so incremental updates
		-- reclaim their callbacks cleanly too.
		local prev_cur = current
		current = { path = path, hook = 0, context = context, reads = reads, instance = path, in_component = false }
		local own_mods = expand_mods(v.mods, path, context)
		current = prev_cur
		for _, m in ipairs(own_mods) do
			out.mods[#out.mods + 1] = m
		end
		out.instance = path
		out.reads = {}
		for id in pairs(reads) do
			out.reads[#out.reads + 1] = id
		end
	end
	instances[path] = { node = v, context = outer, reads = reads, out = out }
	stale[path] = nil
	return out
end

-- The entry's tree, from `root` (the entry module's value: a function).
function __render(root)
	__callbacks, scopes = {}, {}
	free_cbs, next_cb, instance_cbs = {}, 0, {}
	instances, stale = {}, {}
	computeds, ctx_hooks, inst_props_ver = {}, {}, {}
	update_ctx = nil
	__dirty = false
	return expand(__nui(root, {}), "", {})
end

local function drop_hooks(prefix)
	local match = prefix .. "#"
	local len = #match
	for k in pairs(computeds) do
		if string.sub(k, 1, len) == match then
			computeds[k] = nil
		end
	end
	for k in pairs(ctx_hooks) do
		if string.sub(k, 1, len) == match then
			ctx_hooks[k] = nil
		end
	end
end

-- Re-renders the instances that read a parameter in `changed` (a set of
-- ids) or whose state changed: the outermost of them only, each as
-- { path, tree }. The root among them is the whole page again.
function __update(changed)
	__dirty = false
	for id in pairs(changed) do
		data_ver[id] = (data_ver[id] or 0) + 1
	end
	local dirty = {}
	local dirty_set = {}
	for path, i in pairs(instances) do
		local hit = stale[path]
		for id in pairs(changed) do
			hit = hit or i.reads[id]
		end
		if hit then
			local target = path
			while instances[target] and instances[target].alias do
				target = instances[target].alias
			end
			if not dirty_set[target] then
				dirty_set[target] = true
				dirty[#dirty + 1] = target
			end
			dirty_set[path] = true
		end
	end
	local has_dirty_desc = {}
	for d in pairs(dirty_set) do
		for p in pairs(instances) do
			if p ~= d and within(d, p) then
				has_dirty_desc[p] = true
			end
		end
	end
	table.sort(dirty, function(a, b)
		return #a < #b
	end)
	local done, out = {}, {}
	for _, path in ipairs(dirty) do
		local inner = false
		for _, d in ipairs(done) do
			inner = inner or within(path, d)
		end
		if not inner then
			done[#done + 1] = path
			local i = instances[path]
			if i then
				local ctx = {
					dirty_set = dirty_set,
					has_dirty_desc = has_dirty_desc,
					kept = {},
					root = path,
				}
				update_ctx = ctx
				local ok, tree = pcall(expand, i.node, path, i.context)
				update_ctx = nil
				if not ok then
					error(tree, 0)
				end
				for p in pairs(instances) do
					if within(p, path) and not ctx.kept[p] then
						release_cbs(p)
						drop_hooks(p)
						instances[p] = nil
						inst_props_ver[p] = nil
					end
				end
				out[#out + 1] = { path = path, tree = tree }
			end
		end
	end
	return out
end
