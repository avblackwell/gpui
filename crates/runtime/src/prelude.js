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
    exit: function () {},
    formatDateTime: function (d, f) { return __formatDate(d, f, 'yyyy-MM-dd HH:mm:ss'); },
    formatDate: function (d, f) { return __formatDate(d, f, 'yyyy-MM-dd'); },
    formatTime: function (d, f) { return __formatDate(d, f, 'HH:mm:ss'); },
    darker: function (c, f) { return __scaleColor(c, 1 / (f === undefined ? 2 : f)); },
    lighter: function (c, f) { return __scaleColor(c, f === undefined ? 1.5 : f); },
    tint: function (base, tint) {
        var b = __parseColor(base), t = __parseColor(tint);
        if (!b || !t) return base;
        var a = t[3];
        return __QtFunctions.rgba(b[0] + (t[0] - b[0]) * a, b[1] + (t[1] - b[1]) * a,
            b[2] + (t[2] - b[2]) * a, b[3]);
    },
    alpha: function (c, a) {
        var p = __parseColor(c);
        return p ? __QtFunctions.rgba(p[0], p[1], p[2], a) : c;
    },
    colorEqual: function (a, b) {
        var x = __parseColor(a), y = __parseColor(b);
        if (!x || !y) return a === b;
        for (var n = 0; n < 4; n++) if (Math.abs(x[n] - y[n]) > 1 / 512) return false;
        return true;
    },
    color: function (c) { return c; },
    font: function (f) { return f; },
    vector3d: function (x, y, z) { return { x: x, y: y, z: z }; },
    openUrlExternally: function (url) { console.log('openUrlExternally: ' + url); return true; },
    resolvedUrl: function (url) { return String(url); },
    url: function (url) { return String(url); },
    isQtObject: function (o) { return !!(o && o.__idx !== undefined); },
    locale: function (name) { return __locale(name); },
    createComponent: function (url) { return __componentObject({ url: String(url) }); },
    createQmlObject: function (text, parent) {
        return __componentObject({ text: String(text) }).createObject(parent);
    },
    application: { name: '', version: '', organization: '', domain: '', state: 'ApplicationActive', active: true },
    styleHints: { mousePressAndHoldInterval: 800, keyboardInputInterval: 400, startDragDistance: 10 },
    platform: { os: 'gpui' }
};

// Colors as [r, g, b, a] from 0 to 1: `#rgb`, `#rrggbb`, `#aarrggbb` and common names.
var __colorNames = {
    black: '#000000', white: '#ffffff', red: '#ff0000', green: '#008000', blue: '#0000ff',
    yellow: '#ffff00', cyan: '#00ffff', magenta: '#ff00ff', gray: '#808080', grey: '#808080',
    lightgray: '#d3d3d3', darkgray: '#a9a9a9', orange: '#ffa500', purple: '#800080',
    transparent: '#00000000', lime: '#00ff00', navy: '#000080', teal: '#008080',
    silver: '#c0c0c0', maroon: '#800000', olive: '#808000', pink: '#ffc0cb', brown: '#a52a2a'
};
function __parseColor(c) {
    if (c && typeof c === 'object' && 'r' in c) return [c.r, c.g, c.b, c.a === undefined ? 1 : c.a];
    if (typeof c !== 'string') return null;
    var s = c.trim().toLowerCase();
    if (__colorNames[s]) s = __colorNames[s];
    if (s[0] !== '#') return null;
    s = s.slice(1);
    if (s.length === 3) s = s[0] + s[0] + s[1] + s[1] + s[2] + s[2];
    var a = 1;
    if (s.length === 8) { a = parseInt(s.slice(0, 2), 16) / 255; s = s.slice(2); }
    if (s.length !== 6 || isNaN(parseInt(s, 16))) return null;
    return [parseInt(s.slice(0, 2), 16) / 255, parseInt(s.slice(2, 4), 16) / 255, parseInt(s.slice(4, 6), 16) / 255, a];
}
function __scaleColor(c, f) {
    var p = __parseColor(c);
    if (!p) return c;
    // In HSV, as Qt does: the value scales, and past white the saturation gives way.
    var max = Math.max(p[0], p[1], p[2]), min = Math.min(p[0], p[1], p[2]);
    var v = max, sat = max === 0 ? 0 : (max - min) / max, h = 0, d = max - min;
    if (d > 0) {
        if (max === p[0]) h = ((p[1] - p[2]) / d) % 6;
        else if (max === p[1]) h = (p[2] - p[0]) / d + 2;
        else h = (p[0] - p[1]) / d + 4;
        h /= 6;
        if (h < 0) h += 1;
    }
    v *= f;
    if (v > 1) { sat = Math.max(0, sat - (v - 1)); v = 1; }
    var i = Math.floor(h * 6), fr = h * 6 - i, q = v * (1 - sat), r1 = v * (1 - sat * fr), t1 = v * (1 - sat * (1 - fr));
    var rgb = [[v, t1, q], [r1, v, q], [q, v, t1], [q, r1, v], [t1, q, v], [v, q, r1]][i % 6];
    return __QtFunctions.rgba(rgb[0], rgb[1], rgb[2], p[3]);
}

// Qt's date formats: `yyyy-MM-dd`, `hh:mm AP`, `dddd d MMMM`, and the locale formats.
var __days = ['Sunday', 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday'];
var __months = ['January', 'February', 'March', 'April', 'May', 'June', 'July', 'August',
    'September', 'October', 'November', 'December'];
function __pad(n, w) { n = String(n); while (n.length < w) n = '0' + n; return n; }
function __formatDate(d, format, fallback) {
    if (!(d instanceof Date)) d = new Date(d);
    if (isNaN(d.getTime())) return '';
    if (typeof format !== 'string' || /^(Default|System|ISO|Text|RFC)|Locale/.test(format)
        || format === 'ShortFormat' || format === 'LongFormat' || format === 'NarrowFormat') {
        if (format === 'ISODate' || format === 'Qt.ISODate') return d.toISOString().slice(0, 19);
        format = /Long/.test(String(format)) ? 'dddd d MMMM yyyy HH:mm:ss'.slice(0, fallback.length > 10 ? 25 : 16) : fallback;
    }
    var pm = /ap/i.test(format);
    var out = '', k = 0;
    while (k < format.length) {
        var c = format[k];
        if (c === "'") {
            var end = format.indexOf("'", k + 1);
            if (end < 0) end = format.length;
            out += end === k + 1 ? "'" : format.slice(k + 1, end);
            k = end + 1;
            continue;
        }
        var run = 1;
        while (format[k + run] === c) run++;
        var h = d.getHours();
        switch (c) {
            case 'y': out += run >= 4 ? __pad(d.getFullYear(), 4) : __pad(d.getFullYear() % 100, 2); break;
            case 'M': out += run >= 4 ? __months[d.getMonth()] : run === 3 ? __months[d.getMonth()].slice(0, 3) : __pad(d.getMonth() + 1, run); break;
            case 'd': out += run >= 4 ? __days[d.getDay()] : run === 3 ? __days[d.getDay()].slice(0, 3) : __pad(d.getDate(), run); break;
            case 'h': out += __pad(pm ? (h % 12 || 12) : h, Math.min(run, 2)); break;
            case 'H': out += __pad(h, Math.min(run, 2)); break;
            case 'm': out += __pad(d.getMinutes(), Math.min(run, 2)); break;
            case 's': out += __pad(d.getSeconds(), Math.min(run, 2)); break;
            case 'z': out += __pad(d.getMilliseconds(), 3); break;
            case 'A': case 'a':
                if (format[k + 1] === 'P' || format[k + 1] === 'p') {
                    var mark = h < 12 ? 'AM' : 'PM';
                    out += c === 'a' ? mark.toLowerCase() : mark;
                    run = 2;
                } else out += c.repeat(run);
                break;
            default: out += c.repeat(run);
        }
        k += run;
    }
    return out;
}
function __locale(name) {
    return {
        name: name || 'en_US', decimalPoint: '.', groupSeparator: ',', zeroDigit: '0',
        amText: 'AM', pmText: 'PM', firstDayOfWeek: 0, measurementSystem: 0,
        dayName: function (n, f) { return f === 1 || f === 'ShortFormat' || f === 'Locale.ShortFormat' ? __days[n % 7].slice(0, 3) : __days[n % 7]; },
        monthName: function (n, f) { return f === 1 || f === 'ShortFormat' || f === 'Locale.ShortFormat' ? __months[n % 12].slice(0, 3) : __months[n % 12]; },
        dateFormat: function () { return 'yyyy-MM-dd'; },
        timeFormat: function () { return 'HH:mm:ss'; },
        toString: function () { return name || 'en_US'; }
    };
}
// QML's additions to JavaScript: `"%1 of %2".arg(a).arg(b)`, dates and numbers formatted
// for a locale with a format.
String.prototype.arg = function (value) {
    var s = String(this), low = null;
    var re = /%(\d+)/g, m;
    while ((m = re.exec(s)) !== null) {
        var n = parseInt(m[1], 10);
        if (low === null || n < low) low = n;
    }
    if (low === null) return s;
    return s.split('%' + low).join(String(value));
};
(function () {
    var date = Date.prototype.toLocaleDateString, time = Date.prototype.toLocaleTimeString,
        both = Date.prototype.toLocaleString, number = Number.prototype.toLocaleString;
    Date.prototype.toLocaleDateString = function (locale, format) {
        return format !== undefined || (locale && locale.decimalPoint) ? __formatDate(this, format, 'yyyy-MM-dd') : date.apply(this, arguments);
    };
    Date.prototype.toLocaleTimeString = function (locale, format) {
        return format !== undefined || (locale && locale.decimalPoint) ? __formatDate(this, format, 'HH:mm:ss') : time.apply(this, arguments);
    };
    Date.prototype.toLocaleString = function (locale, format) {
        return format !== undefined || (locale && locale.decimalPoint) ? __formatDate(this, format, 'yyyy-MM-dd HH:mm:ss') : both.apply(this, arguments);
    };
    Number.prototype.toLocaleString = function (locale, format, precision) {
        if (format === undefined && !(locale && locale.decimalPoint)) return number.apply(this, arguments);
        var digits = precision === undefined ? 2 : precision;
        var fixed = Number(this).toFixed(digits).split('.');
        fixed[0] = fixed[0].replace(/\B(?=(\d{3})+(?!\d))/g, ',');
        return fixed.join('.');
    };
})();
// Translations show their source text, with `%1` placeholders left for `.arg()`.
function qsTr(text) { return String(text); }
function qsTranslate(context, text) { return String(text); }
function qsTrId(id) { return String(id); }
function QT_TR_NOOP(text) { return text; }
function QT_TRANSLATE_NOOP(context, text) { return text; }
function QT_TRID_NOOP(id) { return id; }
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
    if (v.__component) return JSON.stringify({ v: 'qmlcomponent:' + JSON.stringify(v.__component) });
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

// Popups, Dialogs, Menus and Drawers open and close; the host draws them while
// `visible`.
function __shortType(i) { var t = __types[i] || ''; return t.slice(t.lastIndexOf('.') + 1); }
function __isPopup(i) {
    var t = __shortType(i);
    return t === 'Popup' || t === 'Dialog' || t === 'Menu' || t === 'Drawer' || t === 'ToolTip';
}
function __openPopup(i) {
    if (__peek(i, 'visible') === true) return;
    __emitArgs(i, 'aboutToShow', []);
    __input(i, 'visible', true);
    __input(i, 'opened', true);
    if (__shortType(i) === 'Drawer') __input(i, 'position', 1);
    __emitArgs(i, 'opened', []);
    __settle();
}
function __closePopup(i) {
    if (__peek(i, 'visible') !== true) return;
    __emitArgs(i, 'aboutToHide', []);
    __input(i, 'visible', false);
    __input(i, 'opened', false);
    if (__shortType(i) === 'Drawer') __input(i, 'position', 0);
    __emitArgs(i, 'closed', []);
    __settle();
}
var __popupMethods = {
    open: function (i) { return function () { __openPopup(i); }; },
    close: function (i) { return function () { __closePopup(i); }; },
    popup: function (i) {
        // Menu.popup(x, y): at a point in its parent, else where the pointer last was.
        return function (x, y) {
            if (typeof x === 'number' && typeof y === 'number') { __input(i, 'x', x); __input(i, 'y', y); }
            else if (__pointer) { __input(i, 'x', __pointer[0]); __input(i, 'y', __pointer[1]); }
            __openPopup(i);
        };
    },
    dismiss: function (i) { return function () { __closePopup(i); }; },
    accept: function (i) { return function () { __emitArgs(i, 'accepted', []); __closePopup(i); }; },
    reject: function (i) { return function () { __emitArgs(i, 'rejected', []); __closePopup(i); }; },
    done: function (i) {
        return function (result) {
            __input(i, 'result', result);
            __emitArgs(i, result === 1 ? 'accepted' : 'rejected', []);
            __closePopup(i);
        };
    },
    show: function (i) { return function (text) { if (text !== undefined) __input(i, 'text', text); __openPopup(i); }; },
    hide: function (i) { return function () { __closePopup(i); }; },
    toggle: function (i) { return function () { if (__peek(i, 'visible') === true) __closePopup(i); else __openPopup(i); }; }
};
// Where the pointer last went down, in the root's coordinates, for Menu.popup().
var __pointer = null;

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

// Instances: parts of the design made while it runs (delegates' rows, what Loaders load,
// StackView pages, objects made from code). Their objects look names up in their own
// ids and roles, their root, then the instance they are in, then the file.
var __scopeOf = [];      // object index -> instance number
var __inst = {};         // number -> { ids, roles, root, owner, parent, scope, outer }
var __forward = {};      // a component instance's root -> the item in the file it is
function __instance(n, owner, parent, root) {
    var s = { ids: {}, roles: {}, root: root, owner: owner, parent: parent };
    s.scope = new Proxy({}, {
        has: function (t, k) { return typeof k === 'string' && (k in s.ids || k in s.roles); },
        get: function (t, k) { return k in s.ids ? s.ids[k] : s.roles[k]; },
        set: function (t, k, v) {
            if (k in s.ids) return false;
            if (s.roles.model && k in s.roles.model) s.roles.model[k] = v;
            else s.roles[k] = v;
            return true;
        }
    });
    // What the instances it is in know: their ids, roles and roots' members.
    var find = function (k) {
        for (var m = s.parent; m !== null && m !== undefined; m = __inst[m].parent) {
            var p = __inst[m];
            if (k in p.ids || k in p.roles) return p;
            if (k in __objects[p.root]) return { root: __objects[p.root] };
        }
        return null;
    };
    s.outer = new Proxy({}, {
        has: function (t, k) { return typeof k === 'string' && s.parent !== null && find(k) !== null; },
        get: function (t, k) {
            var p = find(k);
            if (!p) return undefined;
            if (p.root && p.ids === undefined) return p.root[k];
            return k in p.ids ? p.ids[k] : p.roles[k];
        },
        set: function (t, k, v) { var p = find(k); if (p && p.ids === undefined) p.root[k] = v; return true; }
    });
    __inst[n] = s;
}
// A delegate's roles: `index`, `model.role`, each role by name, `modelData`, and the
// view's attached `ListView.isCurrentItem` and `ListView.view`.
function __setRoles(n, json, view) {
    var flat = JSON.parse(json), roles = {}, model = {}, attached = {};
    for (var k in flat) {
        var dot = k.indexOf('.');
        if (dot < 0) roles[k] = flat[k];
        else if (k.slice(0, dot) === 'model') model[k.slice(dot + 1)] = flat[k];
        else { var g = k.slice(0, dot); (attached[g] = attached[g] || {})[k.slice(dot + 1)] = flat[k]; }
    }
    if (view !== null) {
        var index = roles.index;
        // `model.done = true` writes the row of the ListModel the view shows.
        roles.model = new Proxy(model, {
            get: function (t, k) { return t[k]; },
            set: function (t, k, v) {
                t[k] = v;
                var m = __objects[view].model;
                if (m && m.__type === 'ListModel') m.setProperty(index, k, v);
                return true;
            }
        });
        var type = __shortType(view);
        attached[type] = attached[type] || {};
        for (var a in attached) attached[a].view = __objects[view];
    }
    for (var a2 in attached) roles[a2] = attached[a2];
    __inst[n].roles = roles;
    // Bindings that read the roles work out again.
    for (var b = 0; b < __bindings.length; b++) {
        if (__scopeOf[__bindings[b].i] === n) __bindings[b].deps = null;
    }
    __dirty = true;
}
function __applyProps(i, json) {
    var props = JSON.parse(json);
    for (var k in props) __write(i, k, props[k]);
}

// Components: `Component { id: card ... }`, `Qt.createComponent(url)` and
// `Qt.createQmlObject(text, parent)` make objects in a parent.
function __componentObject(desc) {
    return {
        __component: desc,
        status: 'Ready',
        url: desc.url || '',
        progress: 1,
        errorString: function () { return ''; },
        createObject: function (parent, props) {
            var at = __host_create(JSON.stringify(desc), parent && parent.__idx !== undefined ? parent.__idx : 0);
            if (at < 0) return null;
            if (props) for (var k in props) __write(at, k, props[k]);
            __dirty = true;
            return __objects[at];
        },
        incubateObject: function (parent, props) {
            var o = this.createObject(parent, props);
            return { status: 'Ready', object: o, onStatusChanged: null };
        },
        toString: function () { return 'QQmlComponent(' + (desc.name || desc.url || '') + ')'; }
    };
}
function __componentId(name, inst) {
    var c = __componentObject({ name: name });
    if (inst !== null && inst !== undefined) __inst[inst].ids[name] = c;
    else __ids[name] = c;
}

// Text fields: selecting and changing their text from code. The host draws the
// selection from `selectionStart` and `selectionEnd`, with the cursor at
// `cursorPosition`.
function __isText(i) {
    var t = __shortType(i);
    return t === 'TextField' || t === 'TextInput' || t === 'TextArea' || t === 'TextEdit';
}
function __textOf(i) { var t = __peek(i, 'text'); return t === undefined || t === null ? '' : String(t); }
function __select(i, from, to, at) {
    var text = __textOf(i), n = text.length;
    from = Math.max(0, Math.min(n, from)); to = Math.max(0, Math.min(n, to));
    var a = Math.min(from, to), z = Math.max(from, to);
    __input(i, 'selectionStart', a);
    __input(i, 'selectionEnd', z);
    __input(i, 'selectedText', text.slice(a, z));
    __input(i, 'cursorPosition', at === undefined ? to : at);
    __settle();
}
function __setText(i, text, at) {
    __input(i, 'text', text);
    __input(i, 'length', text.length);
    __select(i, at, at);
}
var __textMethods = {
    selectAll: function (i) { return function () { __select(i, 0, __textOf(i).length); }; },
    select: function (i) { return function (a, z) { __select(i, a, z); }; },
    deselect: function (i) {
        return function () { var at = __peek(i, 'cursorPosition') || 0; __select(i, at, at); };
    },
    selectWord: function (i) {
        return function () {
            var text = __textOf(i), at = __peek(i, 'cursorPosition') || 0, a = at, z = at;
            while (a > 0 && /\w/.test(text[a - 1])) a--;
            while (z < text.length && /\w/.test(text[z])) z++;
            __select(i, a, z);
        };
    },
    insert: function (i) {
        return function (at, t) { var text = __textOf(i); __setText(i, text.slice(0, at) + t + text.slice(at), at + String(t).length); };
    },
    remove: function (i) {
        return function (a, z) { var text = __textOf(i); __setText(i, text.slice(0, Math.min(a, z)) + text.slice(Math.max(a, z)), Math.min(a, z)); };
    },
    clear: function (i) { return function () { __setText(i, '', 0); }; },
    getText: function (i) { return function (a, z) { return __textOf(i).slice(a, z); }; },
    // There is no clipboard to reach from code here.
    copy: function (i) { return function () {}; },
    cut: function (i) { return function () {}; },
    paste: function (i) { return function () {}; },
    undo: function (i) { return function () {}; },
    redo: function (i) { return function () {}; }
};

// StackViews: a stack of pages, the top one drawn. Each page is described for the host
// as JSON in `__page`: `{url}`, `{name}` (a Component's id), `{slot: true}` (an inline
// `initialItem`), with a serial number so each push is a fresh page.
var __stacks = {};
var __pageSerial = 0;
function __pageOf(item, props) {
    var page = null;
    if (typeof item === 'string') {
        if (item.indexOf('qmlcomponent:') === 0) page = JSON.parse(item.slice(13));
        else page = { url: item };
    } else if (item && item.__component) page = JSON.parse(JSON.stringify(item.__component));
    else if (item && item.slot) page = { slot: true };
    else if (item && item.__idx !== undefined) {
        console.warn('StackView: pushing an item that is already in the file is not shown yet');
        page = { item: item.__idx };
    }
    if (!page) return null;
    page.n = ++__pageSerial;
    if (props) page.props = props;
    return page;
}
function __stackChanged(i) {
    var s = __stacks[i];
    __input(i, 'depth', s.length);
    __input(i, 'empty', s.length === 0);
    __input(i, '__page', s.length ? JSON.stringify(s[s.length - 1]) : '');
    if (!s.length) __input(i, 'currentItem', null);
}
function __stackSetup(i, slot) {
    var init = __peek(i, 'initialItem');
    var first = slot ? __pageOf({ slot: true }) : (init ? __pageOf(init) : null);
    __stacks[i] = first ? [first] : [];
    __stackChanged(i);
}
var __stackMethods = {
    push: function (i) {
        return function (item, props) {
            var list = Array.isArray(item) ? item : [item];
            for (var n = 0; n < list.length; n++) {
                var page = __pageOf(list[n], n === list.length - 1 ? props : undefined);
                if (page) __stacks[i].push(page);
            }
            __stackChanged(i);
            __settle();
            return __peek(i, 'currentItem');
        };
    },
    pop: function (i) {
        return function () {
            if (__stacks[i].length > 1) __stacks[i].pop();
            __stackChanged(i);
            __settle();
            return null;
        };
    },
    replace: function (i) {
        return function (target, item, props) {
            if (item === undefined || (item && typeof item === 'object' && !item.__component && item.__idx === undefined && !Array.isArray(item))) {
                props = item; item = target;
            }
            var page = __pageOf(item, props);
            if (__stacks[i].length) __stacks[i].pop();
            if (page) __stacks[i].push(page);
            __stackChanged(i);
            __settle();
            return __peek(i, 'currentItem');
        };
    },
    clear: function (i) { return function () { __stacks[i] = []; __stackChanged(i); __settle(); }; },
    pushItem: function (i) { return __stackMethods.push(i); },
    popToIndex: function (i) {
        return function (n) { __stacks[i].length = Math.max(1, n + 1); __stackChanged(i); __settle(); };
    },
    get: function (i) { return function () { return __peek(i, 'currentItem'); }; },
    find: function (i) { return function () { return null; }; }
};

function __object(i, type, name, local, inst) {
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
            if (__isPopup(i) && k in __popupMethods) return __popupMethods[k](i);
            if (__shortType(i) === 'StackView' && k in __stackMethods) return __stackMethods[k](i);
            if (__isText(i) && k in __textMethods) return __textMethods[k](i);
            if (k === 'destroy') return function () { __host_destroy(i); };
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
    if (inst !== undefined && inst !== null) {
        __scopeOf[i] = inst;
        if (name) __inst[inst].ids[name] = p;
    } else if (name) __ids[name] = p;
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
        var n = __scopeOf[i];
        if (n !== undefined) {
            var made = new Function('__self', '__root', '__idScope', '__globals', '__outer', '__iroot', '__iscope',
                'with (__globals) with (__root) with (__idScope) with (__outer) with (__iroot) with (__iscope) with (__self) { return (' + source + '\n); }');
            return made(__objects[i], __objects[0], __idScope, __globals, __inst[n].outer,
                __objects[__inst[n].root], __inst[n].scope);
        }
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
    // A project component's root emits for the instance of it in the file, too.
    if (__forward[i] !== undefined) __emitArgs(__forward[i], signal, args);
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
