// The runtime's JavaScript side. Every QML object is a Proxy: reading a property records
// it as a dependency of the binding being computed and asks the host (Rust) for its
// value, unless JavaScript assigned or computed it; writing one tells the host, so the
// canvas shows it. Bindings the host cannot evaluate run here, again whenever one of the
// values they read changes. Change handlers run when a watched value changes.
//
// Host functions, defined by Rust before this runs:
//   __host_get(i, name)        -> encoded value (see __decode)
//   __host_set(i, name, json)  -> stores an encoded value
//   __host_has(i, name)        -> whether object i has a property `name`
//   __host_global(name)        -> an encoded document global (simulated data), or ""
//   __host_count()             -> how many objects the document has
//   __host_rows(i)             -> a ListModel's elements as JSON, as the file has them
//   __host_set_rows(i, json)   -> shows a ListModel's elements as code left them

var __log = [];
function __text(args) {
    return Array.prototype.map.call(args, function (a) {
        if (a && a.__idx !== undefined) return a.__type + '(' + (a.__name || a.__idx) + ')';
        return typeof a === 'object' ? JSON.stringify(a) : String(a);
    }).join(' ');
}
var console = {
    log: function () { __log.push(__text(arguments)); },
    info: function () { __log.push(__text(arguments)); },
    debug: function () { __log.push(__text(arguments)); },
    warn: function () { __log.push('warning: ' + __text(arguments)); },
    error: function () { __log.push('error: ' + __text(arguments)); }
};
var print = console.log;
function __error(where, e) { __log.push('error: ' + where + ': ' + e); }

function __hex(v) {
    v = Math.max(0, Math.min(255, Math.round(v * 255)));
    return (v < 16 ? '0' : '') + v.toString(16);
}
function __hue(p, q, t) {
    if (t < 0) t += 1;
    if (t > 1) t -= 1;
    if (t < 1 / 6) return p + (q - p) * 6 * t;
    if (t < 1 / 2) return q;
    if (t < 2 / 3) return p + (q - p) * (2 / 3 - t) * 6;
    return p;
}
var __later = [];
var __QtFunctions = {
    rgba: function (r, g, b, a) {
        if (a === undefined) a = 1;
        return '#' + (a < 1 ? __hex(a) : '') + __hex(r) + __hex(g) + __hex(b);
    },
    hsla: function (h, s, l, a) {
        var q = l < 0.5 ? l * (1 + s) : l + s - l * s, p = 2 * l - q;
        return __QtFunctions.rgba(__hue(p, q, h + 1 / 3), __hue(p, q, h), __hue(p, q, h - 1 / 3), a);
    },
    hsva: function (h, s, v, a) {
        var l = v * (1 - s / 2);
        var sl = (l === 0 || l === 1) ? 0 : (v - l) / Math.min(l, 1 - l);
        return __QtFunctions.hsla(h, sl, l, a);
    },
    point: function (x, y) { return { x: x, y: y }; },
    size: function (w, h) { return { width: w, height: h }; },
    rect: function (x, y, w, h) { return { x: x, y: y, width: w, height: h }; },
    vector2d: function (x, y) { return { x: x, y: y }; },
    callLater: function (f) {
        var args = Array.prototype.slice.call(arguments, 1);
        __later.push(function () { f.apply(null, args); });
    },
    binding: function (f) { return { __binding: f }; },
    quit: function () {},
    formatDateTime: function (d) { return String(d); },
    formatDate: function (d) { return String(d); },
    formatTime: function (d) { return String(d); },
    platform: { os: 'gpui' }
};
// `Qt.AlignLeft`, `Text.WordWrap`: enum values read as their names, as the host stores
// them.
function __namespace(name, own) {
    return new Proxy(own || {}, {
        get: function (t, k) {
            if (typeof k !== 'string') return undefined;
            if (k in t) return t[k];
            var g = __host_global(name + '.' + k);
            if (g !== '') return __decode(g);
            return k;
        },
        has: function (t, k) { return true; }
    });
}
var Qt = __namespace('Qt', __QtFunctions);
// Names the scope chain does not know: capitalized ones are types used as enum
// namespaces (`Text.AlignHCenter`) or simulated data singletons.
var __namespaces = {};
var __globals = new Proxy({}, {
    has: function (t, k) {
        if (typeof k !== 'string' || k in globalThis) return false;
        return /^[A-Z]/.test(k);
    },
    get: function (t, k) {
        if (typeof k !== 'string') return undefined;
        if (!__namespaces[k]) __namespaces[k] = __namespace(k);
        return __namespaces[k];
    }
});

// Objects: index -> proxy, and what JavaScript holds for each.
var __objects = [];      // proxies
var __members = [];      // functions and signal emitters, by name
var __assigned = [];     // values written by code (a written binding stays broken)
var __bound = [];        // values of bindings computed here
var __local = [];        // for objects only JavaScript knows (timers): name -> true
var __types = [];
var __names = [];
var __handlers = [];     // signal -> [function]
var __bindings = [];     // { i, name, fn, deps, vals }
var __watchers = [];     // { i, name, fn, last }
var __timers = [];
var __deps = null;
var __dirty = false;
var __ids = {};

function __decode(text) {
    if (text === '') return undefined;
    return __unwrap(JSON.parse(text));
}
function __unwrap(e) {
    if (e.v !== undefined) return e.v;
    if (e.i !== undefined) return __objects[e.i];
    if (e.g !== undefined) return __group(e.o, e.g);
    if (e.a !== undefined) return e.a.map(__unwrap);
    if (e.n !== undefined) return null;
    return undefined;
}
function __encode(v) {
    if (v === null) return '{"n":1}';
    if (v === undefined) return '';
    if (typeof v === 'number' || typeof v === 'boolean' || typeof v === 'string')
        return JSON.stringify({ v: v });
    if (v.__idx !== undefined) return JSON.stringify({ i: v.__idx });
    return '';
}

var __groups = {};
function __group(i, name) {
    var key = i + '.' + name;
    if (__groups[key]) return __groups[key];
    var p = new Proxy({}, {
        get: function (t, k) {
            if (typeof k !== 'string') return undefined;
            return __read(i, name + '.' + k);
        },
        set: function (t, k, v) { __write(i, name + '.' + k, v); return true; }
    });
    __groups[key] = p;
    return p;
}

function __peek(i, k) {
    if (k in __assigned[i]) return __assigned[i][k];
    if (k in __bound[i]) return __bound[i][k];
    if (__local[i]) return undefined;
    return __decode(__host_get(i, k));
}
function __read(i, k) {
    if (__deps) __deps.push([i, k]);
    return __peek(i, k);
}
// A write from code: breaks the property's binding, as in Qt.
function __write(i, k, v) {
    if (v && v.__binding) {
        var f = v.__binding;
        __assigned[i][k] = undefined;
        delete __assigned[i][k];
        __bindings.push({ i: i, name: k, fn: f, deps: null, vals: null });
        __dirty = true;
        return;
    }
    for (var b = 0; b < __bindings.length; b++) {
        if (__bindings[b].i === i && __bindings[b].name === k) { __bindings.splice(b, 1); b--; }
    }
    delete __bound[i][k];
    __assigned[i][k] = v;
    if (!__local[i]) {
        var e = __encode(v);
        if (e !== '') __host_set(i, k, e);
    }
    __dirty = true;
}
// A value the host sets from outside, such as `pressed` while the pointer is down. It
// does not count as written by code.
function __input(i, k, v) {
    __assigned[i][k] = v;
    var e = __encode(v);
    if (e !== '') __host_set(i, k, e);
    __dirty = true;
}

// ListModels: their elements live here once code reads them, and go back to the host
// whenever code changes them, so views show the change.
var __rows = {};
function __rowsOf(i) {
    if (!__rows[i]) {
        var text = __host_rows(i);
        __rows[i] = text ? JSON.parse(text) : [];
    }
    if (__deps) __deps.push([i, '__version']);
    return __rows[i];
}
function __rowsChanged(i) {
    __assigned[i].__version = (__assigned[i].__version || 0) + 1;
    __host_set_rows(i, JSON.stringify(__rows[i]));
    __input(i, 'count', __rows[i].length);
}
function __copyRow(o) {
    var row = {};
    for (var k in o) if (Object.prototype.hasOwnProperty.call(o, k)) row[k] = o[k];
    return row;
}
var __listMethods = {
    count: function (i) { return __rowsOf(i).length; },
    get: function (i) {
        return function (n) {
            var row = __rowsOf(i)[n];
            if (!row) return undefined;
            return new Proxy(row, {
                get: function (t, k) { return t[k]; },
                set: function (t, k, v) { t[k] = v; __rowsChanged(i); return true; }
            });
        };
    },
    append: function (i) {
        return function (o) {
            var rows = __rowsOf(i), list = Array.isArray(o) ? o : [o];
            for (var n = 0; n < list.length; n++) rows.push(__copyRow(list[n]));
            __rowsChanged(i);
        };
    },
    insert: function (i) {
        return function (at, o) {
            var rows = __rowsOf(i), list = Array.isArray(o) ? o : [o];
            for (var n = 0; n < list.length; n++) rows.splice(at + n, 0, __copyRow(list[n]));
            __rowsChanged(i);
        };
    },
    remove: function (i) {
        return function (at, count) {
            __rowsOf(i).splice(at, count === undefined ? 1 : count);
            __rowsChanged(i);
        };
    },
    clear: function (i) { return function () { __rowsOf(i).length = 0; __rowsChanged(i); }; },
    set: function (i) {
        return function (at, o) {
            var rows = __rowsOf(i);
            if (at === rows.length) rows.push(__copyRow(o));
            else if (rows[at]) for (var k in o) rows[at][k] = o[k];
            __rowsChanged(i);
        };
    },
    setProperty: function (i) {
        return function (at, role, v) {
            var rows = __rowsOf(i);
            if (rows[at]) { rows[at][role] = v; __rowsChanged(i); }
        };
    },
    move: function (i) {
        return function (from, to, count) {
            var rows = __rowsOf(i), moved = rows.splice(from, count === undefined ? 1 : count);
            Array.prototype.splice.apply(rows, [to, 0].concat(moved));
            __rowsChanged(i);
        };
    }
};

function __object(i, type, name, local) {
    __types[i] = type;
    __names[i] = name;
    __members[i] = {};
    __assigned[i] = {};
    __bound[i] = {};
    __handlers[i] = {};
    __local[i] = local || null;
    var p = new Proxy({}, {
        get: function (t, k) {
            if (k === '__idx') return i;
            if (k === '__type') return __types[i];
            if (k === '__name') return __names[i];
            if (typeof k !== 'string') return undefined;
            if (k in __members[i]) return __members[i][k];
            if (k === 'toString') return function () { return __types[i] + '(' + (__names[i] || i) + ')'; };
            if (k === 'forceActiveFocus') return function () { __setFocus(i); };
            if (__types[i] === 'ListModel' && k in __listMethods) return __listMethods[k](i);
            return __read(i, k);
        },
        set: function (t, k, v) { __write(i, k, v); return true; },
        has: function (t, k) {
            if (typeof k !== 'string') return false;
            if (k in __members[i] || k in __assigned[i] || k in __bound[i]) return true;
            if (__local[i]) return k in __local[i];
            return __host_has(i, k);
        }
    });
    __objects[i] = p;
    if (name) __ids[name] = p;
    return p;
}

var __idScope = new Proxy({}, {
    has: function (t, k) { return typeof k === 'string' && k in __ids; },
    get: function (t, k) { return __ids[k]; }
});

// Compiles `source` (a function expression) in the scope of object `i`: its own members,
// then ids, then the root's members, then type namespaces and globals.
function __compile(i, source, where) {
    try {
        var make = new Function('__self', '__root', '__idScope', '__globals',
            'with (__globals) with (__root) with (__idScope) with (__self) { return (' + source + '\n); }');
        return make(__objects[i], __objects[0], __idScope, __globals);
    } catch (e) {
        __error(where, e);
        return null;
    }
}

function __function(i, name, source) {
    var f = __compile(i, source, __names[i] + '.' + name);
    if (f) __members[i][name] = function () { return f.apply(__objects[i], arguments); };
}
function __signal(i, name) {
    __members[i][name] = function () { __emitArgs(i, name, Array.prototype.slice.call(arguments)); };
}
function __handler(i, signal, params, body, where) {
    var f = __compile(i, 'function (' + params + ') {' + body + '\n}', where);
    if (!f) return;
    (__handlers[i][signal] = __handlers[i][signal] || []).push(f);
    var m = /^(.+)Changed$/.exec(signal);
    if (m && !(signal in __members[i])) __watchers.push({ i: i, name: m[1], fn: f, last: undefined, ready: false });
}
// A Connections object's handler on whatever `target` names.
function __connection(i, target, signal, params, body, where) {
    var t = __compile(i, 'function () { return (' + target + '\n); }', where + '.target');
    var obj;
    try { obj = t && t(); } catch (e) { __error(where + '.target', e); }
    if (!obj || obj.__idx === undefined) return;
    __handler(obj.__idx, signal, params, body, where);
    // The handler runs in the Connections' scope, which is its containing object's.
    var list = __handlers[obj.__idx][signal];
    var f = list.pop();
    var g = __compile(i, 'function (' + params + ') {' + body + '\n}', where);
    if (g) list.push(g);
    var m = /^(.+)Changed$/.exec(signal);
    if (m) {
        for (var w = 0; w < __watchers.length; w++) if (__watchers[w].fn === f) __watchers[w].fn = g;
    }
}
function __binding(i, name, source, where) {
    var f = __compile(i, 'function () ' + source, where);
    if (f) __bindings.push({ i: i, name: name, fn: f, deps: null, vals: null, where: where });
}

function __emitArgs(i, signal, args) {
    var list = __handlers[i][signal];
    if (!list) return;
    for (var h = 0; h < list.length; h++) {
        try { list[h].apply(__objects[i], args); }
        catch (e) { __error((__names[i] || __types[i]) + '.on' + signal[0].toUpperCase() + signal.slice(1), e); }
    }
    __dirty = true;
}
function __emit(i, signal, argsJson) {
    __emitArgs(i, signal, JSON.parse(argsJson));
    __settle();
}
function __handles(i, signal) { return !!(__handlers[i] && __handlers[i][signal]); }

function __changed(b) {
    if (!b.deps) return true;
    for (var d = 0; d < b.deps.length; d++) {
        if (__peek(b.deps[d][0], b.deps[d][1]) !== b.vals[d]) return true;
    }
    return false;
}
function __run(b) {
    var saved = __deps;
    __deps = [];
    var v;
    try { v = b.fn(); }
    catch (e) { __deps = saved; __error(b.where || (__names[b.i] + '.' + b.name), e); b.deps = []; b.vals = []; return false; }
    var deps = __deps;
    __deps = saved;
    b.deps = deps;
    b.vals = deps.map(function (d) { return __peek(d[0], d[1]); });
    if (b.name === null) return false;
    var old = b.name in __bound[b.i] ? __bound[b.i][b.name] : undefined;
    if (old === v && b.name in __bound[b.i]) return false;
    __bound[b.i][b.name] = v;
    if (!__local[b.i]) {
        var e = __encode(v);
        if (e !== '') __host_set(b.i, b.name, e);
    }
    return true;
}

var __states = [];   // { name, when: binding }
var __explicitState = null;
function __stateWhen(name, source) {
    var f = __compile(0, 'function () { return (' + source + '\n); }', 'state ' + name + '.when');
    if (f) __states.push({ name: name, b: { i: 0, name: null, fn: f, deps: null, vals: null }, on: false });
}

// Recomputes what changed and runs change handlers, until nothing moves.
function __settle() {
    for (var pass = 0; pass < 20; pass++) {
        var moved = false;
        while (__later.length) { var f = __later.shift(); try { f(); } catch (e) { __error('Qt.callLater', e); } moved = true; }
        for (var b = 0; b < __bindings.length; b++) {
            var bd = __bindings[b];
            if (__changed(bd) && __run(bd)) moved = true;
        }
        if (__states.length) {
            var chosen = null;
            for (var s = 0; s < __states.length; s++) {
                var st = __states[s];
                if (__changed(st.b)) {
                    var saved = __deps; __deps = [];
                    try { st.on = !!st.b.fn(); } catch (e) { st.on = false; }
                    st.b.deps = __deps; __deps = saved;
                    st.b.vals = st.b.deps.map(function (d) { return __peek(d[0], d[1]); });
                }
                if (st.on && chosen === null) chosen = st.name;
            }
            var want = chosen !== null ? chosen : (__explicitState !== null ? __explicitState : null);
            if (want !== null && __peek(0, 'state') !== want) { __host_set(0, 'state', JSON.stringify({ v: want })); moved = true; }
        }
        for (var w = 0; w < __watchers.length; w++) {
            var wt = __watchers[w];
            var now = __peek(wt.i, wt.name);
            if (!wt.ready) { wt.ready = true; wt.last = now; continue; }
            if (now !== wt.last) {
                wt.last = now;
                try { wt.fn.call(__objects[wt.i]); }
                catch (e) { __error((__names[wt.i] || __types[wt.i]) + '.on' + wt.name[0].toUpperCase() + wt.name.slice(1) + 'Changed', e); }
                moved = true;
            }
        }
        if (!moved && !__dirty) return;
        __dirty = false;
    }
}

// Timers, which only JavaScript knows.
function __timer(i) {
    var t = { i: i, elapsed: 0, was: false };
    __members[i].start = function () { __write(i, 'running', true); };
    __members[i].stop = function () { __write(i, 'running', false); };
    __members[i].restart = function () { __write(i, 'running', true); t.was = false; };
    __timers.push(t);
}
function __fire(t) { __emitArgs(t.i, 'triggered', []); __settle(); }
// Moves the clock on by `ms` milliseconds, firing every timer that comes due.
function __advance(ms) {
    __settle();
    for (var n = 0; n < __timers.length; n++) {
        var t = __timers[n], i = t.i;
        if (!__peek(i, 'running')) { t.was = false; continue; }
        if (!t.was) {
            t.was = true;
            t.elapsed = 0;
            if (__peek(i, 'triggeredOnStart')) __fire(t);
            continue;
        }
        t.elapsed += ms;
        var interval = Math.max(1, Number(__peek(i, 'interval')) || 1);
        var fired = 0;
        while (__peek(i, 'running') && t.was && t.elapsed >= interval && fired < 1000) {
            t.elapsed -= interval;
            fired++;
            if (!__peek(i, 'repeat')) __write(i, 'running', false);
            __fire(t);
        }
        if (fired === 1000) t.elapsed = 0;
    }
}
function __runningTimers() {
    for (var n = 0; n < __timers.length; n++) if (__peek(__timers[n].i, 'running')) return true;
    return false;
}

// Keyboard focus: the object `forceActiveFocus()` was last called on, or -1 for the
// one whose `focus` is set.
var __focus = -1;
function __setFocus(i) {
    if (__focus === i) return;
    if (__focus >= 0) __input(__focus, 'activeFocus', false);
    __focus = i;
    __input(i, 'activeFocus', true);
    __settle();
}
// A key press or release for object `i`: its specific handler (`Keys.onReturnPressed`,
// accepted unless it says otherwise), then `Keys.onPressed` (not accepted unless it
// says so), then the same on its parents until one accepts it.
function __key(i, generic, specific, eventJson) {
    var j = i, guard = 0, accepted = false;
    while (j !== undefined && j !== null && guard++ < 100) {
        var hs = specific ? __handlers[j]['keys.' + specific] : null;
        var hg = __handlers[j]['keys.' + generic];
        accepted = false;
        if (hs) {
            var e1 = JSON.parse(eventJson);
            e1.accepted = true;
            __emitArgs(j, 'keys.' + specific, [e1]);
            accepted = e1.accepted;
        }
        if (!accepted && hg) {
            var e2 = JSON.parse(eventJson);
            e2.accepted = false;
            __emitArgs(j, 'keys.' + generic, [e2]);
            accepted = e2.accepted;
        }
        if (accepted) break;
        var p = __local[j] ? null : __peek(j, 'parent');
        j = p && p.__idx !== undefined ? p.__idx : null;
    }
    __settle();
    return accepted;
}

// Evaluates `source` in object i's scope, as an encoded value; runs statements there.
function __evalIn(i, source) {
    var f = __compile(i, 'function () { return (' + source + '\n); }', 'animation');
    if (!f) return '';
    try { return __encode(f.call(__objects[i])); } catch (e) { __error('animation', e); return ''; }
}
function __runIn(i, source) {
    var f = __compile(i, 'function () {' + source + '\n}', 'ScriptAction');
    if (!f) return;
    try { f.call(__objects[i]); } catch (e) { __error('ScriptAction', e); }
    __settle();
}
// Animation objects' methods: the host starts and stops them by their `running`.
var __restarts = [];
function __animation(i) {
    __members[i].start = function () { __write(i, 'running', true); };
    __members[i].stop = function () { __write(i, 'running', false); };
    __members[i].restart = function () { __restarts.push(i); __write(i, 'running', true); };
    __members[i].complete = function () { __write(i, 'running', false); };
}
