function ci = predint(mdl, t, level, ~, ~)
% Stand-in for predint(mdl,t,level,'observation','off') on the shimmed robust fit.
t = t(:);
X = t .^ (mdl.degree:-1:0);
centre = X * mdl.coefficients;
leverage = sum((X * mdl.inverse_normal) .* X, 2);
if mdl.dof > 0
    critical = tinv((1 + level) / 2, mdl.dof);
else
    critical = NaN;
end
half = critical * mdl.sigma * sqrt(1 + leverage);
ci = [centre - half, centre + half];
end
