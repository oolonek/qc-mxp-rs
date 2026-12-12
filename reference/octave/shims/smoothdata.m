function B = smoothdata(A, method, window)
% Stand-in for Matlab smoothdata(A,'gaussian',window) on a vector, the only call QC:MXP makes.
% Kernel standard deviation window/5, centred window truncated at the edges, NaN omitted.
if ~strcmp(method, 'gaussian')
    error('shim:smoothdata', 'only the gaussian method is shimmed');
end
A = A(:);
n = numel(A);
sigma = window / 5;
behind = floor(window / 2);
ahead = floor((window - 1) / 2);
B = nan(n, 1);
for i = 1:n
    idx = max(1, i - behind):min(n, i + ahead);
    v = A(idx);
    w = exp(-0.5 * ((idx(:) - i) / sigma) .^ 2);
    keep = ~isnan(v);
    if any(keep)
        B(i) = sum(w(keep) .* v(keep)) / sum(w(keep));
    end
end
end
