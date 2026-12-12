/// Where Sensor Widgets get their readings.
pub trait SensorSource {
    /// The current reading for a Vendor App data source such as
    /// `cpuLayout_temperature`, or `None` when it is not available.
    fn read(&mut self, source: &str) -> Option<f64>;
}

/// No sensors at all: every widget shows "--". Stands in until the sensor
/// readers exist.
pub struct NoSensors;

impl SensorSource for NoSensors {
    fn read(&mut self, _source: &str) -> Option<f64> {
        None
    }
}
