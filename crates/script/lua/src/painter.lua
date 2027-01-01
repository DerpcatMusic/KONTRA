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
		assert(len < math.huge, "expected a finite line length")
		if #dash == 0 or len == 0 then
			return emit({ { "M", x1, y1 }, { "L", x2, y2 } }, false)
		end
		for _, step in ipairs(dash) do
			assert(math.abs(step) < math.huge, "expected finite dash lengths")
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
		assert(math.abs(x) < math.huge and math.abs(y) < math.huge, "expected a finite circle center")
		assert(r >= 0 and r < math.huge, "expected a finite circle radius")
		if r == 0 then return end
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
