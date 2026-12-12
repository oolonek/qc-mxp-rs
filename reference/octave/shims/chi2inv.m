function x = chi2inv(p, v)
% Inverse chi-square CDF through the core gammaincinv, Statistics Toolbox stand-in.
if v <= 0
    x = NaN;
    return;
end
x = 2 * gammaincinv(p, v / 2);
end
