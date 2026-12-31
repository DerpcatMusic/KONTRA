-- Private setup for one native instrument. The user chunk receives only env.
local tags = ...
local K = {}
local function check(spec, fields, kind)
    assert(type(spec) == "table", kind .. " expects a table")
    for key in pairs(spec) do
        if not fields[key] then error(kind .. ": unsupported field " .. tostring(key), 3) end
    end
end

local function list(values, kind)
    assert(type(values) == "table", kind .. " expects a list")
    local n, largest = 0, 0
    for key in pairs(values) do
        assert(type(key) == "number" and key >= 1 and key % 1 == 0, kind .. ": invalid index")
        largest = math.max(largest, key)
        n += 1
    end
    assert(largest == n, kind .. ": sparse list")
    return n
end

-- Query membership is private. Multiple selectors can narrow the same bank.
local members = {}
local methods = {}
local function selectZones(parent, filter)
    assert(type(filter) == "table", "zones expects a tag filter")
    local tests = {}
    for field, wanted in pairs(filter) do
        assert(type(field) == "string", "expected tag name")
        local accepted = {}
        local options = type(wanted) == "table" and wanted or { wanted }
        assert(list(options, field) > 0, "empty tag choices for " .. field)
        for _, value in ipairs(options) do
            assert(type(value) == "string", "expected a string tag for " .. field)
            accepted[value] = true
        end
        tests[field] = accepted
    end
    local result = {}
    for i, id in ipairs(parent or tags) do
        local index = parent and id or i
        local match = true
        for field, accepted in pairs(tests) do
            if not accepted[tags[index][field]] then
                match = false
                break
            end
        end
        if match then table.insert(result, index) end
    end
    assert(#result > 0, "zone selector matched nothing")
    local query = table.freeze(setmetatable({}, { __index = methods }))
    members[query] = result
    return query
end

function K.zones(filter)
    return selectZones(nil, filter)
end

function methods:where(filter)
    return selectZones(assert(members[self], "invalid zone selection"), filter)
end

function methods:distinct(field)
    assert(type(field) == "string", "expected tag name")
    local seen, values = {}, {}
    for _, i in ipairs(assert(members[self], "invalid zone selection")) do
        local value = assert(tags[i][field], "missing " .. field .. " on zone " .. i)
        if not seen[value] then
            seen[value] = true
            table.insert(values, value)
        end
    end
    table.sort(values)
    return table.freeze(values)
end

local bindings, controllers, blends = {}, {}, {}
function K.bind(spec)
    check(spec, { target = true, property = true, value = true }, "bind")
    local ids = assert(members[spec.target], "expected a zone target")
    local name, value = spec.property, spec.value
    assert(name == "gainDb" or name == "tune", "expected gainDb or tune")
    assert(type(value) == "number" and math.abs(value) < math.huge, "expected a finite trim")
    local handle = table.freeze({})
    bindings[handle] = { ids = ids, name = name, value = value }
    return handle
end

function K.cc(n)
    assert(type(n) == "number" and n >= 0 and n <= 119 and n % 1 == 0, "expected CC 0..119")
    local handle = table.freeze({})
    controllers[handle] = n
    return handle
end

local function axis(input, tag, layers, law, kind)
    local cc = assert(controllers[input], kind .. " requires K.cc")
    local count = list(layers, "layers")
    assert(count >= 2 and count <= 128, "expected 2..128 layers")
    assert(law == "power" or law == "linear", "expected linear or power law")
    local stops = {}
    for i, layer in ipairs(layers) do
        assert(type(layer) == "string" and #layer > 0 and not stops[layer], "expected unique layer names")
        stops[layer] = { cc = cc, index = i, count = count, linear = law == "linear", tag = tag }
    end
    local handle = table.freeze({})
    blends[handle] = { stops = stops, tag = tag, kind = kind, count = count }
    return handle
end

function K.blend(spec)
    check(spec, { input = true, layers = true }, "blend")
    return axis(spec.input, "layer", spec.layers, "power", "blend")
end

function K.morph(spec)
    check(spec, { input = true, tag = true, stops = true, law = true }, "morph")
    assert(type(spec.tag) == "string" and #spec.tag > 0, "expected morph tag")
    return axis(spec.input, spec.tag, spec.stops, spec.law, "morph")
end

local function apply(result, ids, handle, kind)
    local blend = assert(blends[handle], "expected K." .. kind)
    assert(blend.kind == kind, "expected K." .. kind)
    result.corners *= blend.count
    local seen = {}
    for _, i in ipairs(ids) do
        local layer = tags[i][blend.tag]
        local stop = assert(blend.stops[layer], "unknown or missing " .. blend.tag .. " on zone " .. i)
        seen[layer] = true
        table.insert(result[i], stop)
    end
    for layer in pairs(blend.stops) do
        assert(seen[layer], "missing " .. blend.tag .. " stop " .. layer)
    end
end

local instruments = {}
function K.instrument(spec)
    check(spec, { id = true, source = true, bindings = true, dynamics = true, morph = true }, "instrument")
    assert(type(spec.id) == "string" and #spec.id > 0, "expected instrument id")
    local ids = assert(members[spec.source], "expected instrument source")
    local result = { id = spec.id, corners = 1 }
    for _, i in ipairs(ids) do result[i] = {} end
    if spec.bindings ~= nil then
        list(spec.bindings, "bindings")
        for _, handle in ipairs(spec.bindings) do
            local binding = assert(bindings[handle], "expected K.bind")
            for _, i in ipairs(binding.ids) do
                local edit = assert(result[i], "binding outside source on zone " .. i)
                assert(edit[binding.name] == nil, "duplicate " .. binding.name .. " on zone " .. i)
                edit[binding.name] = binding.value
            end
        end
    end
    if spec.dynamics ~= nil and blends[spec.morph] then
        assert(blends[spec.morph].tag ~= "layer", "two axes cannot own the layer tag")
    end
    if spec.dynamics ~= nil then apply(result, ids, spec.dynamics, "blend") end
    if spec.morph ~= nil then apply(result, ids, spec.morph, "morph") end
    local handle = table.freeze({})
    instruments[handle] = result
    return handle
end

table.freeze(K)
local env = {
    require = function(name)
        assert(name == "@kontra/v1", "only @kontra/v1 is available")
        return K
    end,
    ipairs = ipairs, assert = assert, type = type, tonumber = tonumber,
    table = table.freeze({ insert = table.insert }),
    math = table.freeze({ abs = math.abs, floor = math.floor, ceil = math.ceil,
        min = math.min, max = math.max, clamp = math.clamp }),
}
return env, function(value)
    return (assert(instruments[value], "return K.instrument { ... }"))
end
