function run_reference(matrix_dir, config_path, out_dir, seed)
% Runs the original QC:MXP functions on a data set exported by `qcmxp export-matrix`.
% Mirrors QCmXP.mlapp: preQCRSCclean (pre-filter), optimiseAndCorrectTable (serial engine) and the
% per-batch and complete statistics of BatchCalcStatsTable.
here = fileparts(mfilename('fullpath'));
addpath(getenv('QCMXP_ORIGINAL_SRC'));
pkg load splines;
renamed = tempname(); mkdir(renamed);
source = fileread(which('csaps'));
fid = fopen(fullfile(renamed, 'csaps_pkg.m'), 'w');
fputs(fid, strrep(source, 'function [ret,p,sigma2,unc_yi,df]=csaps(', 'function [ret,p,sigma2,unc_yi,df]=csaps_pkg('));
fclose(fid);
addpath(renamed);
addpath(fullfile(here, 'shims'));
addpath(fullfile(here, 'adapted'));
rand('state', seed);
warning('off', 'all');

meta = dlmread(fullfile(matrix_dir, 'meta.csv'), ',', 1, 0);
X0 = dlmread(fullfile(matrix_dir, 'X.csv'), ',');
t = meta(:, 1); Batch = meta(:, 2);
isQC = logical(meta(:, 3)); isSample = logical(meta(:, 4)); isBlank = logical(meta(:, 5));
isREF = logical(meta(:, 6)); isIgnore = logical(meta(:, 7));
config = jsondecode(fileread(config_path));
if ~exist(out_dir, 'dir'), mkdir(out_dir); end

% ---- preQCRSCclean --------------------------------------------------------------------------
nFeatures = size(X0, 2);
ubatch = unique(Batch(isQC));
NumOfBatches = numel(ubatch);
Xqc = X0(isQC, :); Xqc(Xqc <= 0) = nan; qcBatch = Batch(isQC);
pmissing = zeros(nFeatures, NumOfBatches); numMissing = zeros(nFeatures, NumOfBatches);
if sum(isBlank) > 0 && config.LOQfilter
    Xblank = X0(isBlank, :); Xblank(Xblank <= 0) = nan; blankBatch = Batch(isBlank);
end
for i = 1:NumOfBatches
    XU = Xqc(qcBatch == ubatch(i), :);
    if sum(isBlank) > 0 && config.LOQfilter
        BU = Xblank(blankBatch == ubatch(i), :);
        XU = LowerThanBlankAsNaN(XU, BU, config.RelativeLOQ);
    end
    pmissing(:, i) = (100 * sum(isnan(XU)) ./ size(XU, 1))';
    numMissing(:, i) = sum(isnan(XU));
end
total_pmissing = 100 * sum(numMissing, 2) ./ sum(isQC);
if all(pmissing(:) == 0)
    keep = true(nFeatures, 1);
else
    temp = pmissing <= config.MissingQCPreFilterPercentage;
    switch config.MissingQCPreFilterMode
        case 'EveryBatch', keep = all(temp, 2);
        case 'AnyBatch', keep = any(temp, 2);
        case 'Complete', keep = total_pmissing <= config.MissingQCPreFilterPercentage;
        case 'NBatch', keep = sum(temp, 2) >= min(config.MissingQCPreFilterBatchN, NumOfBatches);
        otherwise, keep = true(nFeatures, 1);
    end
end
dlmwrite(fullfile(out_dir, 'prefilter.csv'), [pmissing, total_pmissing, keep], 'precision', 17);

% ---- optimiseAndCorrectTable (serial) ---------------------------------------------------------
X = X0(:, keep);
NumOfFeatures = size(X, 2); NumOfObjects = size(X, 1);
ub = unique(Batch);
if config.RemoveZeros, X(X <= 0) = NaN; end
if config.LogTransformedCorrection, X(X <= 0) = NaN; X = log10(X); end
Z = nan(size(X)); gammaVals = nan(NumOfFeatures, numel(ub)); numOutliers = nan(NumOfFeatures, 1);
tic;
for i = 1:NumOfFeatures
    [Z(:, i), ~, gammaVals(i, :), ~, oo, ~, ~, ~, ooREF] = OptimiseAndCorrectFeatureX(config, t, X(:, i), Batch, isQC, isSample, isBlank, isREF, -1, -1);
    numOutliers(i) = length(oo) + length(ooREF);
end
elapsed = toc;
if config.LogTransformedCorrection, Z = power(10, Z); end
dlmwrite(fullfile(out_dir, 'Z.csv'), Z, 'precision', 17);
dlmwrite(fullfile(out_dir, 'gamma.csv'), gammaVals, 'precision', 17);
dlmwrite(fullfile(out_dir, 'noutliers.csv'), numOutliers, 'precision', 17);
fid = fopen(fullfile(out_dir, 'timing.txt'), 'w'); fprintf(fid, '%.6f\n', elapsed); fclose(fid);

% ---- statistics (BatchCalcStatsTable for each batch and complete) -----------------------------
statsSample = isSample & ~isIgnore;
Xs = Z;
if config.RemoveZeros, Xs(Xs <= 0) = NaN; end
if config.LogTransformedCorrection, Xs(Xs <= 0) = NaN; Xs = log10(Xs); end
fields = {'qcRSD', 'qcRSDlower95CI', 'qcRSDupper95CI', 'sampleRSD', 'sampleRSDlower95CI', 'sampleRSDupper95CI', ...
          'refRSD', 'dRatio', 'blankRatio', 'sampleMissingPerc', 'qcMissingPerc'};
groups = [num2cell(ub(:)'), {-1}];
out = nan(NumOfFeatures, numel(fields) * numel(groups));
col = 0;
for g = 1:numel(groups)
    if groups{g} == -1, rows = true(NumOfObjects, 1); else, rows = Batch == groups{g}; end
    for i = 1:NumOfFeatures
        S = calcStats(Xs(rows, i), isQC(rows), statsSample(rows), isBlank(rows), isREF(rows), ...
            'Logged', config.LogTransformedCorrection, 'BlankRatioMethod', config.BlankRatioMethod, 'RelativeLOQ', config.RelativeLOQ);
        for f = 1:numel(fields)
            out(i, col + f) = S.(fields{f});
        end
    end
    col = col + numel(fields);
end
% calcStatsTable forces the complete blankRatio to the maximum of the batch blankRatios.
blank = find(strcmp(fields, 'blankRatio'));
batchBlank = out(:, blank + (0:numel(ub) - 1) * numel(fields));
out(:, col - numel(fields) + blank) = max(batchBlank, [], 2);
dlmwrite(fullfile(out_dir, 'stats.csv'), out, 'precision', 17);
end
