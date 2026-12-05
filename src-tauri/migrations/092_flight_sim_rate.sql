-- (05/12) #32: highest simulation rate of a flight flown with time
-- acceleration. NULL = flown in real time.
ALTER TABLE flight_log ADD COLUMN max_sim_rate REAL;
