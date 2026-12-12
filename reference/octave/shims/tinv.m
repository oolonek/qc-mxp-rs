function x = tinv(p, v)
% Inverse Student t CDF through the core betaincinv, Statistics Toolbox stand-in.
z = betaincinv(2 * min(p, 1 - p), v / 2, 0.5);
x = sign(p - 0.5) .* sqrt(v .* (1 ./ z - 1));
end
