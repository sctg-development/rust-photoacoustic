function board = readBoard(file)
%READBOARD Values and connections of a KiCad net list.
%   board = readBoard(file) returns a structure:
%     value  dictionary, reference -> number in base units (ohm, farad, henry).  Parts without a number (U5, J6...)
%            are absent, so that asking for one stops the note instead of giving a wrong figure.
%     pins   dictionary, "U36.2" -> name of its net
%     nets   dictionary, name of a net -> {list of its pins}
%   Why the net list: the note must follow the schematic.  A value typed by hand here would stay when the design changes.
text = fileread(file);
parts = extractBetween(text, "(components", "(libparts");
nets = extractAfter(text, "(nets");

% The first "value" after a reference is the one of the part: KiCad writes them in this order.
found = regexp(parts{1}, '\(comp\s+\(ref "([^"]+)"\)\s+\(value "([^"]*)"', "tokens");
board.value = dictionary(string.empty, double.empty);
for k = 1:numel(found)
    number = toNumber(found{k}{2});
    if ~isnan(number), board.value(found{k}{1}) = number; end
end

board.pins = dictionary(string.empty, string.empty);
board.nets = dictionary(string.empty, cell.empty);
blocks = regexp(nets, '\(net\s+\(code', "split");
for k = 2:numel(blocks)
    name = regexp(blocks{k}, '\(name "([^"]*)"\)', "tokens", "once");
    nodes = regexp(blocks{k}, '\(ref "([^"]+)"\)\s+\(pin "([^"]+)"', "tokens");
    list = strings(1, numel(nodes));
    for n = 1:numel(nodes), list(n) = nodes{n}{1} + "." + nodes{n}{2}; end
    board.nets(name{1}) = {list};
    board.pins(list) = repmat(string(name{1}), size(list));
end
end

function number = toNumber(text)
%TONUMBER "3k4", "0R1 3W", "2.2n", "10u 50V" -> number in base units; NaN when the text is not a value.
% Only the first word counts: the rest is a voltage, a current or a power.
found = regexp(text, '^(\d+\.?\d*)([pnumkMR]?)(\d*)(\s|$)', "tokens", "once");
number = NaN;
if isempty(found), return, end
scale = dictionary(["p" "n" "u" "m" "k" "M" "R" ""], [1e-12 1e-9 1e-6 1e-3 1e3 1e6 1 1]);
% In "3k4" the letter stands for the decimal point.
digits = found{1};
if ~isempty(found{3}), digits = [digits '.' found{3}]; end
number = str2double(digits) * scale(string(found{2}));
end
