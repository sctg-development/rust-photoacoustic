function checks = addCheck(checks, id, question, value, sense, limit, unit, known)
%ADDCHECK Compares a result with its limit and adds a line to the table of the criteria.
%   sense is "<=" or ">=".  known = true marks a design problem that is confirmed and not yet corrected.
%
%   Three outcomes:
%     limit respected, known = false   "met"
%     limit missed,    known = true    "NOT MET": it is printed and stays in the table, the note goes on
%     anything else                    error.  A new problem must stop the build; and a problem that has been corrected
%                                      must lose its mark here, otherwise the table would hide its return.
arguments
    checks table
    id string
    question string
    value double
    sense string
    limit double
    unit string
    known logical = false
end
if sense == "<=", good = value <= limit; else, good = value >= limit; end
assert(good || known, "%s: %s: %.4g %s, limit %s %.4g", id, question, value, unit, sense, limit)
assert(~(good && known), "%s is now met: remove its mark in the note", id)
words = ["met" "NOT MET"];
verdict = words(1 + ~good);
checks = [checks; table(id, question, value, sense + " " + compose("%.4g", limit), unit, verdict, ...
    'VariableNames', ["Id" "Criterion" "Result" "Limit" "Unit" "Verdict"])];
fprintf("%-8s %s  %s: %.4g %s (limit %s %.4g)\n", verdict, id, question, value, unit, sense, limit)
end
