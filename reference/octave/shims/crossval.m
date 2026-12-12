function mse = crossval(~, t, y, ~, predfun, ~, nfold, ~, mcreps)
% Stand-in for crossval('mse',t,y,'predfun',f,'kfold',k,'mcreps',m): random k-fold partitions with
% fold sizes differing by at most one, squared errors summed over the test folds and divided by n,
% averaged over the repetitions. Random draws come from Octave's generator, not Matlab's.
n = numel(y);
if nfold > n
    error('shim:crossval', 'more folds than observations');
end
total = 0;
for rep = 1:mcreps
    labels = mod(0:n-1, nfold) + 1;
    labels = labels(randperm(n));
    sse = 0;
    for fold = 1:nfold
        test = labels == fold;
        if ~any(test), continue; end
        pred = predfun(t(~test), y(~test), t(test));
        sse = sse + sum((y(test) - pred(:)) .^ 2);
    end
    total = total + sse / n;
end
mse = total / mcreps;
end
