function mdl = fit(t, y, polyfunc, ~, ~)
% Stand-in for the Curve Fitting Toolbox fit(t,y,'polyN','Robust','Bisquare'), written from the
% documented algorithm (MathWorks does not publish the toolbox source): bisquare IRLS, residuals
% adjusted by leverage, scale MAD/0.6745 over the n-p+1 largest absolute residuals, tuning 4.685.
degree = sscanf(polyfunc, 'poly%d');
t = t(:); y = y(:);
keep = isfinite(t) & isfinite(y);
t = t(keep); y = y(keep);
p = degree + 1;
n = numel(y);
if n < p
    error('shim:fit', 'too few points');
end
X = t .^ (degree:-1:0);
[Q, R] = qr(X, 0);
if any(abs(diag(R)) < 1e-12 * max(1, max(abs(R(:)))))
    error('shim:fit', 'singular design');
end
b = R \ (Q' * y);
h = min(sum(Q .^ 2, 2), 0.9999);
w = ones(n, 1);
for iteration = 1:50
    r = (y - X * b) ./ sqrt(1 - h);
    a = sort(abs(r));
    s = median(a(min(p, n):end)) / 0.6745;
    if ~(s > 0) || ~isfinite(s), break; end
    u = r / (4.685 * s);
    w = (abs(u) < 1) .* (1 - u .^ 2) .^ 2;
    sw = sqrt(w);
    bnew = (X .* sw) \ (y .* sw);
    change = max(abs(bnew - b));
    sz = max(max(abs(bnew)), max(abs(b)));
    b = bnew;
    if change <= 1e-6 * max(sz, eps), break; end
end
res = y - X * b;
effective = max(sum(w) - p, 1);
mdl.sigma = sqrt(sum(w .* res .^ 2) / effective);
mdl.coefficients = b;
mdl.degree = degree;
mdl.dof = n - p;
Xw = X .* sqrt(w);
mdl.inverse_normal = inv(Xw' * Xw);
end
