%MAKE_NOTE Builds the Live Script, the PDF and the pictures from laser_smart_note.m, the only source.
%   In this folder:  matlab -batch make_note        (R2024b, no toolbox)
%   Then look at each page of the PDF: a green run says nothing about its layout.
cd(fileparts(mfilename("fullpath")))

% Plain run first.  In the Live Editor an error is written in the document and the export goes on; here it stops.
% MATLAB prefers the .mlx to the .m of the same name: the old document would run instead of the source, and its limits with it.
if isfile("laser_smart_note.mlx"), delete("laser_smart_note.mlx"), end
close all
laser_smart_note
names = ["converter_loops" "modulation" "temperatures" "noise"];    % same order as the figures of the note
assert(numel(findobj(groot, "Type", "figure")) == numel(names), "A figure was added or removed: update the names")
for k = 1:numel(names)
    exportgraphics(figure(k), fullfile("images", names(k) + ".png"), Resolution=110)
end
close all

% MATLAB has no public function to turn a .m into a .mlx.  These internal ones exist in R2024b; with another version,
% open the .m in the Live Editor and use "Save as".
source = fullfile(pwd, 'laser_smart_note');
matlab.internal.liveeditor.openAndSave([source '.m'], [source '.mlx']);
matlab.internal.liveeditor.executeAndSave([source '.mlx']);
export([source '.mlx'], [source '.pdf'], Run=true);
disp("laser_smart_note.mlx and .pdf written")
